//! Saved agent skills (ai-agent spec).

use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::ids::{AgentSkillId, TenantId, WorkspaceId};
use cyberarche_domain::skills::AgentSkill;

#[async_trait]
pub trait AgentSkillRepository: Send + Sync {
    async fn add(&self, skill: &AgentSkill) -> AppResult<()>;
    /// Newest first.
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentSkill>>;
    async fn get(&self, tenant: &TenantId, id: &AgentSkillId) -> AppResult<Option<AgentSkill>>;
    async fn update(&self, skill: &AgentSkill) -> AppResult<()>;
    async fn delete(&self, tenant: &TenantId, id: &AgentSkillId) -> AppResult<()>;
}
