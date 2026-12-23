//! The audit trail of agent runs (ai-agent spec).

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::{AgentRunId, DocumentId, TenantId, UserId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRun {
    pub id: AgentRunId,
    pub tenant_id: TenantId,
    pub user_id: UserId,
    pub document_id: Option<DocumentId>,
    pub model: String,
    pub prompt: String,
    pub tools_used: Vec<String>,
    pub outcome: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[async_trait]
pub trait AgentRunRepository: Send + Sync {
    async fn add(&self, run: &AgentRun) -> AppResult<()>;
    async fn list_for_document(
        &self,
        tenant: &TenantId,
        document: &DocumentId,
    ) -> AppResult<Vec<AgentRun>>;
}
