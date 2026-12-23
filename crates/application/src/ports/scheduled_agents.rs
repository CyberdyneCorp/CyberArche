//! Scheduled agent tasks and their runs (autonomous-agents spec).

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::{ScheduledAgentTaskId, TenantId, WorkspaceId};
use cyberarche_domain::scheduled_agents::{AgentTaskRun, ScheduledAgentTask};

#[async_trait]
pub trait ScheduledAgentRepository: Send + Sync {
    async fn add(&self, task: &ScheduledAgentTask) -> AppResult<()>;
    async fn get(
        &self,
        tenant: &TenantId,
        id: &ScheduledAgentTaskId,
    ) -> AppResult<Option<ScheduledAgentTask>>;
    /// Newest first.
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<ScheduledAgentTask>>;
    async fn update(&self, task: &ScheduledAgentTask) -> AppResult<()>;
    async fn delete(&self, tenant: &TenantId, id: &ScheduledAgentTaskId) -> AppResult<()>;
    /// Atomically leases one due task of any tenant, unless another scheduler
    /// holds an unexpired lease on it.
    async fn claim_due(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
    ) -> AppResult<Option<ScheduledAgentTask>>;
    /// Ends the lease and sets the next run.
    async fn release(
        &self,
        id: &ScheduledAgentTaskId,
        next_run_at: Option<DateTime<Utc>>,
    ) -> AppResult<()>;
    async fn record_run(&self, run: &AgentTaskRun) -> AppResult<()>;
    /// Newest first.
    async fn list_runs(
        &self,
        tenant: &TenantId,
        task: &ScheduledAgentTaskId,
        limit: usize,
    ) -> AppResult<Vec<AgentTaskRun>>;
}
