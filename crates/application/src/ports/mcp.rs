//! External MCP servers (external-mcp-connectors spec).

use crate::error::AppResult;
use crate::ports::llm::ToolSpec;
use async_trait::async_trait;
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::ids::{ConnectorId, TenantId, WorkspaceId};
use serde_json::{Map, Value};

/// `credentials` is sent as a bearer token; it is empty for open servers.
#[async_trait]
pub trait McpClient: Send + Sync {
    /// Connects and lists the tools; fails when the handshake does.
    async fn list_tools(&self, endpoint: &str, credentials: &str) -> AppResult<Vec<ToolSpec>>;
    async fn call_tool(
        &self,
        endpoint: &str,
        credentials: &str,
        tool: &str,
        arguments: &Map<String, Value>,
    ) -> AppResult<String>;
}

/// Encrypts secrets at rest.
pub trait SecretBox: Send + Sync {
    fn encrypt(&self, plaintext: &str) -> Vec<u8>;
    fn decrypt(&self, ciphertext: &[u8]) -> AppResult<String>;
}

#[async_trait]
pub trait ConnectorRepository: Send + Sync {
    async fn add(&self, connector: &Connector, encrypted_credentials: &[u8]) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &ConnectorId) -> AppResult<Option<Connector>>;
    /// The encrypted credentials; fails with `NotFound` for an unknown id.
    async fn credentials(&self, id: &ConnectorId) -> AppResult<Vec<u8>>;
    /// Oldest first.
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Connector>>;
    async fn by_slug(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        slug: &str,
    ) -> AppResult<Option<Connector>>;
    async fn update(&self, connector: &Connector) -> AppResult<()>;
    async fn delete(&self, tenant: &TenantId, id: &ConnectorId) -> AppResult<()>;
}
