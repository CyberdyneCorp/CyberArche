//! Agent tasks that run on a schedule (autonomous-agents spec).
//!
//! A task runs with the permissions of its owner. Its output goes to a document,
//! the owner is notified, and every run is recorded.

use super::agent::{AgentUseCases, BackgroundLimits};
use super::documents::{CreateDocument, DocumentUseCases};
use super::notifications::NotificationDispatcher;
use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::scheduled_agents::ScheduledAgentRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use chrono::{DateTime, Duration, Utc};
use cyberarche_domain::DomainError;
use cyberarche_domain::ids::{DocumentId, ScheduledAgentTaskId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::notifications::Notification;
use cyberarche_domain::scheduled_agents::{
    AgentTaskRun, ScheduledAgentTask, next_cron_time, validate_cron,
};
use serde_json::json;
use std::sync::Arc;

const LEASE_SECONDS: i64 = 300;
const NO_ANSWER_RETRY_SECONDS: i64 = 300;
const MAX_PER_TICK: usize = 100;
const DETAIL_CHARS: usize = 500;
const LISTED_RUNS: usize = 20;

#[derive(Debug, Clone)]
pub struct NewScheduledTask {
    pub name: String,
    pub instruction: String,
    pub schedule_cron: String,
    /// Where the output goes. Without one, every run creates a document.
    pub document_id: Option<DocumentId>,
    pub max_tool_rounds: i32,
    pub max_wall_seconds: i32,
    pub max_actions: i32,
}

impl Default for NewScheduledTask {
    fn default() -> Self {
        Self {
            name: String::new(),
            instruction: String::new(),
            schedule_cron: String::new(),
            document_id: None,
            max_tool_rounds: 8,
            max_wall_seconds: 120,
            max_actions: 20,
        }
    }
}

pub struct ScheduledAgentUseCases {
    pub tasks: Arc<dyn ScheduledAgentRepository>,
    pub agent: Arc<AgentUseCases>,
    pub documents: Arc<DocumentUseCases>,
    pub notifications: Arc<NotificationDispatcher>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

/// How a run went, for the audit record.
struct Report {
    outcome: String,
    detail: String,
    tools_used: Vec<String>,
}

fn owner(task: &ScheduledAgentTask) -> CallerContext {
    CallerContext::new(task.owner_id.clone(), task.tenant_id.clone())
}

fn cut(text: &str) -> String {
    text.chars().take(DETAIL_CHARS).collect()
}

impl ScheduledAgentUseCases {
    pub async fn create(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        new: NewScheduledTask,
    ) -> AppResult<ScheduledAgentTask> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let (name, instruction) = (new.name.trim(), new.instruction.trim());
        if name.is_empty() || instruction.is_empty() {
            return Err(AppError::validation(
                "task name and instruction are required",
            ));
        }
        validate_cron(&new.schedule_cron)?;
        let now = self.clock.now();
        let task = ScheduledAgentTask {
            id: self.ids.new_id().into(),
            tenant_id: caller.tenant_id.clone(),
            owner_id: caller.user_id.clone(),
            name: name.to_owned(),
            instruction: instruction.to_owned(),
            workspace_id: workspace.clone(),
            document_id: new.document_id,
            enabled: true,
            next_run_at: Some(next_cron_time(&new.schedule_cron, now)?),
            schedule_cron: new.schedule_cron,
            running: false,
            lease_until: None,
            max_tool_rounds: new.max_tool_rounds,
            max_wall_seconds: new.max_wall_seconds,
            max_actions: new.max_actions,
            created_at: now,
            updated_at: now,
        };
        self.tasks.add(&task).await?;
        Ok(task)
    }

    pub async fn list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<ScheduledAgentTask>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.tasks
            .list_for_workspace(&caller.tenant_id, workspace)
            .await
    }

    pub async fn set_enabled(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &ScheduledAgentTaskId,
        enabled: bool,
    ) -> AppResult<ScheduledAgentTask> {
        let mut task = self.controlled_task(caller, workspace, id).await?;
        let now = self.clock.now();
        if enabled {
            task.next_run_at = Some(next_cron_time(&task.schedule_cron, now)?);
        }
        task.enabled = enabled;
        task.updated_at = now;
        self.tasks.update(&task).await?;
        Ok(task)
    }

    pub async fn delete(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &ScheduledAgentTaskId,
    ) -> AppResult<()> {
        self.controlled_task(caller, workspace, id).await?;
        self.tasks.delete(&caller.tenant_id, id).await
    }

    pub async fn list_runs(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &ScheduledAgentTaskId,
    ) -> AppResult<Vec<AgentTaskRun>> {
        self.controlled_task(caller, workspace, id).await?;
        self.tasks
            .list_runs(&caller.tenant_id, id, LISTED_RUNS)
            .await
    }

    /// A task, for its owner or a workspace owner only: it runs with the owner's
    /// permissions, and its runs contain what the agent wrote.
    async fn controlled_task(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &ScheduledAgentTaskId,
    ) -> AppResult<ScheduledAgentTask> {
        let level = self.access.workspace_level(caller, workspace).await?;
        level.require(Role::Viewer, "workspace")?;
        let task = self
            .tasks
            .get(&caller.tenant_id, id)
            .await?
            .filter(|task| task.workspace_id == *workspace)
            .ok_or_else(|| AppError::not_found("task not found"))?;
        if task.owner_id != caller.user_id && !level.reaches(Role::Owner)? {
            return Err(AppError::not_authorized(
                "only the task owner or a workspace owner may do this",
            ));
        }
        Ok(task)
    }

    /// Runs every due task and returns how many ran.
    pub async fn run_due(&self, now: DateTime<Utc>) -> AppResult<usize> {
        let lease_until = now + Duration::seconds(LEASE_SECONDS);
        for executed in 0..MAX_PER_TICK {
            let Some(task) = self.tasks.claim_due(now, lease_until).await? else {
                return Ok(executed);
            };
            self.execute_task(&task, "schedule").await?;
        }
        Ok(MAX_PER_TICK)
    }

    /// Runs one task. A failure of the run itself is recorded, not returned. While nobody
    /// can tell what the owner may do, the run waits instead of being used up.
    pub async fn execute_task(&self, task: &ScheduledAgentTask, trigger: &str) -> AppResult<()> {
        let started_at = self.clock.now();
        let document = self.output_document(task).await;
        if document.as_ref().is_err_and(AppError::is_unavailable) {
            tracing::warn!(
                task = task.id.as_str(),
                "no answer about access; runs later"
            );
            let later = started_at + Duration::seconds(NO_ANSWER_RETRY_SECONDS);
            return self.tasks.release(&task.id, Some(later)).await;
        }
        let document_id = document.as_ref().ok().cloned();
        let report = match document {
            Ok(document) => self.run_as_owner(task, &document).await,
            Err(error) => Err(error),
        };
        let report = match report {
            Ok(report) => report,
            Err(AppError::Domain(DomainError::NotAuthorized(_))) => Report {
                outcome: "denied".to_owned(),
                detail: "owner no longer has access".to_owned(),
                tools_used: Vec::new(),
            },
            Err(error) => Report {
                outcome: "failed".to_owned(),
                detail: cut(&error.to_string()),
                tools_used: Vec::new(),
            },
        };
        let run = AgentTaskRun {
            id: self.ids.new_id().into(),
            tenant_id: task.tenant_id.clone(),
            task_id: task.id.clone(),
            owner_id: task.owner_id.clone(),
            trigger: trigger.to_owned(),
            outcome: report.outcome,
            started_at,
            finished_at: Some(self.clock.now()),
            document_id,
            detail: report.detail,
            tools_used: report.tools_used,
        };
        let recorded = self.tasks.record_run(&run).await;
        // The lease ends even if the record could not be written.
        let next_run_at = next_cron_time(&task.schedule_cron, started_at)?;
        self.tasks.release(&task.id, Some(next_run_at)).await?;
        recorded
    }

    /// The document for the output, a new one if the task names none. It is unavailable
    /// while nobody can tell what the owner may do.
    async fn output_document(&self, task: &ScheduledAgentTask) -> AppResult<DocumentId> {
        let owner = owner(task);
        let level = self.access.workspace_level(&owner, &task.workspace_id);
        let answer = level.await.and_then(|level| level.reaches(Role::Editor));
        if let Err(error) = answer
            && error.is_unavailable()
        {
            return Err(error);
        }
        if let Some(id) = &task.document_id {
            return Ok(id.clone());
        }
        let new = CreateDocument {
            workspace_id: task.workspace_id.clone(),
            title: format!("{} — agent output", task.name),
            parent_id: None,
            teamspace_id: None,
            folder_id: None,
        };
        Ok(self.documents.create(&owner, new).await?.id)
    }

    async fn run_as_owner(&self, task: &ScheduledAgentTask, id: &DocumentId) -> AppResult<Report> {
        let owner = owner(task);
        let limits = BackgroundLimits {
            tool_rounds: usize::try_from(task.max_tool_rounds).unwrap_or(0),
            actions: Some(usize::try_from(task.max_actions).unwrap_or(0)),
            wall_seconds: Some(task.max_wall_seconds.into()),
        };
        let result = self
            .agent
            .run_background(&owner, id, &task.instruction, limits)
            .await?;
        if !result.edited && !result.text.trim().is_empty() {
            let answer = json!({"type": "paragraph", "data": {"text": result.text}});
            self.agent.apply_blocks(&owner, id, &[answer]).await?;
        }
        self.notify_owner(task, id, result.outcome.as_str()).await?;
        Ok(Report {
            outcome: result.outcome.as_str().to_owned(),
            detail: cut(&result.text),
            tools_used: result.tools_used,
        })
    }

    async fn notify_owner(
        &self,
        task: &ScheduledAgentTask,
        document: &DocumentId,
        outcome: &str,
    ) -> AppResult<()> {
        let notification = Notification {
            id: self.ids.new_id().into(),
            tenant_id: task.tenant_id.clone(),
            recipient_id: task.owner_id.clone(),
            kind: "agent_task".to_owned(),
            actor_id: task.owner_id.clone(),
            document_id: Some(document.clone()),
            comment_id: None,
            snippet: format!("Agent task '{}' {outcome}", task.name),
            created_at: self.clock.now(),
            read: false,
        };
        self.notifications.notify(&notification).await
    }
}
