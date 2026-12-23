//! Agent instructions and durable memories, isolated per tenant (ai-agent spec).

use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::agent_persona::{AgentMemory, CustomInstructions};
use cyberarche_domain::ids::{AgentMemoryId, TenantId, UserId, WorkspaceId};

/// Without a user, the methods address the layer shared by the workspace.
#[async_trait]
pub trait CustomInstructionsRepository: Send + Sync {
    async fn get(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: Option<&UserId>,
    ) -> AppResult<Option<CustomInstructions>>;
    /// Adds or replaces a layer.
    async fn upsert(&self, instructions: &CustomInstructions) -> AppResult<()>;
    async fn clear(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: Option<&UserId>,
    ) -> AppResult<()>;
}

/// Lists are newest first.
#[async_trait]
pub trait AgentMemoryRepository: Send + Sync {
    async fn add(&self, memory: &AgentMemory) -> AppResult<()>;
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentMemory>>;
    async fn recent(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        limit: usize,
    ) -> AppResult<Vec<AgentMemory>>;
    /// Memories that share a word with `query`.
    async fn relevant(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<AgentMemory>>;
    async fn get(&self, tenant: &TenantId, id: &AgentMemoryId) -> AppResult<Option<AgentMemory>>;
    async fn update(&self, memory: &AgentMemory) -> AppResult<()>;
    async fn delete(&self, tenant: &TenantId, id: &AgentMemoryId) -> AppResult<()>;
}

/// The words of a query worth matching: three or more letters or digits.
pub fn search_tokens(query: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    for word in query.to_lowercase().split_whitespace() {
        let token: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
        if token.chars().count() >= 3 && !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    tokens
}
