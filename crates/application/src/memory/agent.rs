use super::table::Table;
use crate::error::AppResult;
use crate::ports::agent::{AgentRun, AgentRunRepository};
use crate::ports::agent_memory::{
    AgentMemoryRepository, CustomInstructionsRepository, search_tokens,
};
use crate::ports::scheduled_agents::ScheduledAgentRepository;
use crate::ports::skills::AgentSkillRepository;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::agent_persona::{AgentMemory, CustomInstructions};
use cyberarche_domain::ids::{
    AgentMemoryId, AgentRunId, AgentSkillId, AgentTaskRunId, DocumentId, ScheduledAgentTaskId,
    TenantId, UserId, WorkspaceId,
};
use cyberarche_domain::scheduled_agents::{AgentTaskRun, ScheduledAgentTask};
use cyberarche_domain::skills::AgentSkill;
use std::cmp::Reverse;

#[derive(Debug, Default)]
pub struct MemoryAgentRuns(Table<AgentRunId, AgentRun>);

#[async_trait]
impl AgentRunRepository for MemoryAgentRuns {
    async fn add(&self, run: &AgentRun) -> AppResult<()> {
        self.0.put(run.id.clone(), run.clone());
        Ok(())
    }

    async fn list_for_document(
        &self,
        tenant: &TenantId,
        document: &DocumentId,
    ) -> AppResult<Vec<AgentRun>> {
        let of_document = |run: &AgentRun| run.document_id.as_ref() == Some(document);
        Ok(self
            .0
            .select(|run| run.tenant_id == *tenant && of_document(run)))
    }
}

type Layer = (TenantId, WorkspaceId, Option<UserId>);

#[derive(Debug, Default)]
pub struct MemoryCustomInstructions(Table<Layer, CustomInstructions>);

#[async_trait]
impl CustomInstructionsRepository for MemoryCustomInstructions {
    async fn get(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: Option<&UserId>,
    ) -> AppResult<Option<CustomInstructions>> {
        let layer = (tenant.clone(), workspace.clone(), user.cloned());
        Ok(self.0.get(&layer))
    }

    async fn upsert(&self, instructions: &CustomInstructions) -> AppResult<()> {
        let layer = (
            instructions.tenant_id.clone(),
            instructions.workspace_id.clone(),
            instructions.user_id.clone(),
        );
        self.0.put(layer, instructions.clone());
        Ok(())
    }

    async fn clear(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: Option<&UserId>,
    ) -> AppResult<()> {
        let layer = (tenant.clone(), workspace.clone(), user.cloned());
        self.0.remove(&layer);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryAgentMemories(Table<AgentMemoryId, AgentMemory>);

#[async_trait]
impl AgentMemoryRepository for MemoryAgentMemories {
    async fn add(&self, memory: &AgentMemory) -> AppResult<()> {
        self.0.put(memory.id.clone(), memory.clone());
        Ok(())
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentMemory>> {
        let mut memories = self
            .0
            .select(|memory| memory.tenant_id == *tenant && memory.workspace_id == *workspace);
        memories.sort_by_key(|memory| Reverse(memory.created_at));
        Ok(memories)
    }

    async fn recent(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        limit: usize,
    ) -> AppResult<Vec<AgentMemory>> {
        let mut memories = self.list_for_workspace(tenant, workspace).await?;
        memories.truncate(limit);
        Ok(memories)
    }

    async fn relevant(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<AgentMemory>> {
        let tokens = search_tokens(query);
        let mut memories = self.list_for_workspace(tenant, workspace).await?;
        memories.retain(|memory| {
            let text = memory.text.to_lowercase();
            tokens.iter().any(|token| text.contains(token))
        });
        memories.truncate(limit);
        Ok(memories)
    }

    async fn get(&self, tenant: &TenantId, id: &AgentMemoryId) -> AppResult<Option<AgentMemory>> {
        Ok(self.0.get(id).filter(|memory| memory.tenant_id == *tenant))
    }

    async fn update(&self, memory: &AgentMemory) -> AppResult<()> {
        self.0
            .update_where(|row| row.id == memory.id, |row| *row = memory.clone());
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &AgentMemoryId) -> AppResult<()> {
        self.0
            .retain(|memory| memory.id != *id || memory.tenant_id != *tenant);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryAgentSkills(Table<AgentSkillId, AgentSkill>);

#[async_trait]
impl AgentSkillRepository for MemoryAgentSkills {
    async fn add(&self, skill: &AgentSkill) -> AppResult<()> {
        self.0.put(skill.id.clone(), skill.clone());
        Ok(())
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentSkill>> {
        let mut skills = self
            .0
            .select(|skill| skill.tenant_id == *tenant && skill.workspace_id == *workspace);
        skills.sort_by_key(|skill| Reverse(skill.created_at));
        Ok(skills)
    }

    async fn get(&self, tenant: &TenantId, id: &AgentSkillId) -> AppResult<Option<AgentSkill>> {
        Ok(self.0.get(id).filter(|skill| skill.tenant_id == *tenant))
    }

    async fn update(&self, skill: &AgentSkill) -> AppResult<()> {
        self.0
            .update_where(|row| row.id == skill.id, |row| *row = skill.clone());
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &AgentSkillId) -> AppResult<()> {
        self.0
            .retain(|skill| skill.id != *id || skill.tenant_id != *tenant);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryScheduledAgents {
    tasks: Table<ScheduledAgentTaskId, ScheduledAgentTask>,
    runs: Table<AgentTaskRunId, AgentTaskRun>,
    claiming: tokio::sync::Mutex<()>,
}

fn is_due(task: &ScheduledAgentTask, now: DateTime<Utc>) -> bool {
    let leased = task.running && task.lease_until.is_none_or(|until| until >= now);
    task.enabled && !leased && task.next_run_at.is_some_and(|next| next <= now)
}

#[async_trait]
impl ScheduledAgentRepository for MemoryScheduledAgents {
    async fn add(&self, task: &ScheduledAgentTask) -> AppResult<()> {
        self.tasks.put(task.id.clone(), task.clone());
        Ok(())
    }

    async fn get(
        &self,
        tenant: &TenantId,
        id: &ScheduledAgentTaskId,
    ) -> AppResult<Option<ScheduledAgentTask>> {
        Ok(self.tasks.get(id).filter(|task| task.tenant_id == *tenant))
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<ScheduledAgentTask>> {
        let mut tasks = self
            .tasks
            .select(|task| task.tenant_id == *tenant && task.workspace_id == *workspace);
        tasks.sort_by_key(|task| Reverse(task.created_at));
        Ok(tasks)
    }

    async fn update(&self, task: &ScheduledAgentTask) -> AppResult<()> {
        self.tasks.put(task.id.clone(), task.clone());
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &ScheduledAgentTaskId) -> AppResult<()> {
        self.tasks
            .retain(|task| task.id != *id || task.tenant_id != *tenant);
        Ok(())
    }

    async fn claim_due(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
    ) -> AppResult<Option<ScheduledAgentTask>> {
        let _claiming = self.claiming.lock().await;
        let due = self.tasks.select(|task| is_due(task, now));
        let Some(mut task) = due.into_iter().min_by_key(|task| task.next_run_at) else {
            return Ok(None);
        };
        task.running = true;
        task.lease_until = Some(lease_until);
        self.tasks.put(task.id.clone(), task.clone());
        Ok(Some(task))
    }

    async fn release(
        &self,
        id: &ScheduledAgentTaskId,
        next_run_at: Option<DateTime<Utc>>,
    ) -> AppResult<()> {
        self.tasks.update_where(
            |task| task.id == *id,
            |task| {
                task.running = false;
                task.lease_until = None;
                task.next_run_at = next_run_at;
            },
        );
        Ok(())
    }

    async fn record_run(&self, run: &AgentTaskRun) -> AppResult<()> {
        self.runs.put(run.id.clone(), run.clone());
        Ok(())
    }

    async fn list_runs(
        &self,
        tenant: &TenantId,
        task: &ScheduledAgentTaskId,
        limit: usize,
    ) -> AppResult<Vec<AgentTaskRun>> {
        let mut runs = self
            .runs
            .select(|run| run.tenant_id == *tenant && run.task_id == *task);
        runs.sort_by_key(|run| Reverse(run.started_at));
        runs.truncate(limit);
        Ok(runs)
    }
}
