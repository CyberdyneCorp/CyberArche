use crate::PostgresScheduledAgents;
use crate::database::{Columns, Record, limit};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::ports::scheduled_agents::ScheduledAgentRepository;
use cyberarche_domain::ids::{DocumentId, ScheduledAgentTaskId, TenantId, WorkspaceId};
use cyberarche_domain::scheduled_agents::{AgentTaskRun, ScheduledAgentTask};
use sqlx::query;
use sqlx::types::Json;

impl Record for ScheduledAgentTask {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            owner_id: row.id("owner_id")?,
            name: row.get("name")?,
            instruction: row.get("instruction")?,
            workspace_id: row.id("workspace_id")?,
            schedule_cron: row.get("schedule_cron")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
            document_id: row.optional_id("document_id")?,
            enabled: row.get("enabled")?,
            next_run_at: row.get("next_run_at")?,
            running: row.get("running")?,
            lease_until: row.get("lease_until")?,
            max_tool_rounds: row.get("max_tool_rounds")?,
            max_wall_seconds: row.get("max_wall_seconds")?,
            max_actions: row.get("max_actions")?,
        })
    }
}

impl Record for AgentTaskRun {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            task_id: row.id("task_id")?,
            owner_id: row.id("owner_id")?,
            trigger: row.get("trigger")?,
            outcome: row.get("outcome")?,
            started_at: row.get("started_at")?,
            finished_at: row.get("finished_at")?,
            document_id: row.optional_id("document_id")?,
            detail: row.get("detail")?,
            tools_used: row.json("tools_used")?,
        })
    }
}

#[async_trait]
impl ScheduledAgentRepository for PostgresScheduledAgents {
    async fn add(&self, task: &ScheduledAgentTask) -> AppResult<()> {
        let insert = query(
            "INSERT INTO scheduled_agent_tasks
                 (id, tenant_id, owner_id, name, instruction, workspace_id,
                  document_id, schedule_cron, enabled, next_run_at, running,
                  lease_until, max_tool_rounds, max_wall_seconds, max_actions,
                  created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
        )
        .bind(task.id.as_str())
        .bind(task.tenant_id.as_str())
        .bind(task.owner_id.as_str())
        .bind(&task.name)
        .bind(&task.instruction)
        .bind(task.workspace_id.as_str())
        .bind(task.document_id.as_ref().map(DocumentId::as_str))
        .bind(&task.schedule_cron)
        .bind(task.enabled)
        .bind(task.next_run_at)
        .bind(task.running)
        .bind(task.lease_until)
        .bind(task.max_tool_rounds)
        .bind(task.max_wall_seconds)
        .bind(task.max_actions)
        .bind(task.created_at)
        .bind(task.updated_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(
        &self,
        tenant: &TenantId,
        id: &ScheduledAgentTaskId,
    ) -> AppResult<Option<ScheduledAgentTask>> {
        let select = query("SELECT * FROM scheduled_agent_tasks WHERE tenant_id = $1 AND id = $2");
        self.0
            .first(select.bind(tenant.as_str()).bind(id.as_str()))
            .await
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<ScheduledAgentTask>> {
        let select = query(
            "SELECT * FROM scheduled_agent_tasks
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at DESC",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn update(&self, task: &ScheduledAgentTask) -> AppResult<()> {
        let update = query(
            "UPDATE scheduled_agent_tasks SET
                 name = $3, instruction = $4, document_id = $5, schedule_cron = $6,
                 enabled = $7, next_run_at = $8, running = $9, lease_until = $10,
                 max_tool_rounds = $11, max_wall_seconds = $12, max_actions = $13,
                 updated_at = $14
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(task.tenant_id.as_str())
        .bind(task.id.as_str())
        .bind(&task.name)
        .bind(&task.instruction)
        .bind(task.document_id.as_ref().map(DocumentId::as_str))
        .bind(&task.schedule_cron)
        .bind(task.enabled)
        .bind(task.next_run_at)
        .bind(task.running)
        .bind(task.lease_until)
        .bind(task.max_tool_rounds)
        .bind(task.max_wall_seconds)
        .bind(task.max_actions)
        .bind(task.updated_at);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &ScheduledAgentTaskId) -> AppResult<()> {
        let delete = query("DELETE FROM scheduled_agent_tasks WHERE tenant_id = $1 AND id = $2");
        let delete = delete.bind(tenant.as_str()).bind(id.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }

    /// Schedulers skip rows another one has locked, so each due task is claimed
    /// by only one of them.
    async fn claim_due(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
    ) -> AppResult<Option<ScheduledAgentTask>> {
        let claim = query(
            "UPDATE scheduled_agent_tasks SET running = TRUE, lease_until = $2
             WHERE id = (
                 SELECT id FROM scheduled_agent_tasks
                 WHERE enabled = TRUE AND next_run_at IS NOT NULL
                   AND next_run_at <= $1
                   AND (running = FALSE OR lease_until < $1)
                 ORDER BY next_run_at
                 FOR UPDATE SKIP LOCKED
                 LIMIT 1
             )
             RETURNING *",
        );
        self.0.first(claim.bind(now).bind(lease_until)).await
    }

    async fn release(
        &self,
        id: &ScheduledAgentTaskId,
        next_run_at: Option<DateTime<Utc>>,
    ) -> AppResult<()> {
        let update = query(
            "UPDATE scheduled_agent_tasks
             SET running = FALSE, lease_until = NULL, next_run_at = $2 WHERE id = $1",
        );
        self.0
            .execute(update.bind(id.as_str()).bind(next_run_at))
            .await?;
        Ok(())
    }

    async fn record_run(&self, run: &AgentTaskRun) -> AppResult<()> {
        let insert = query(
            "INSERT INTO agent_task_runs
                 (id, tenant_id, task_id, owner_id, trigger, document_id,
                  outcome, detail, tools_used, started_at, finished_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(run.id.as_str())
        .bind(run.tenant_id.as_str())
        .bind(run.task_id.as_str())
        .bind(run.owner_id.as_str())
        .bind(&run.trigger)
        .bind(run.document_id.as_ref().map(DocumentId::as_str))
        .bind(&run.outcome)
        .bind(&run.detail)
        .bind(Json(&run.tools_used))
        .bind(run.started_at)
        .bind(run.finished_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn list_runs(
        &self,
        tenant: &TenantId,
        task: &ScheduledAgentTaskId,
        count: usize,
    ) -> AppResult<Vec<AgentTaskRun>> {
        let select = query(
            "SELECT * FROM agent_task_runs
             WHERE tenant_id = $1 AND task_id = $2 ORDER BY started_at DESC LIMIT $3",
        )
        .bind(tenant.as_str())
        .bind(task.as_str())
        .bind(limit(count));
        self.0.all(select).await
    }
}
