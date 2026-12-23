use super::table::Table;
use crate::error::{AppError, AppResult};
use crate::ports::api_keys::ApiKeyRepository;
use crate::ports::llm::ToolSpec;
use crate::ports::mcp::{ConnectorRepository, McpClient, SecretBox};
use async_trait::async_trait;
use cyberarche_domain::api_keys::ApiKey;
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::ids::{ConnectorId, TenantId, UserId, WorkspaceId};
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Obscures a secret without protecting it.
#[derive(Debug, Clone, Copy, Default)]
pub struct NaiveSecretBox;

const MARK: &[u8] = b"enc:";

impl SecretBox for NaiveSecretBox {
    fn encrypt(&self, plaintext: &str) -> Vec<u8> {
        MARK.iter()
            .copied()
            .chain(plaintext.bytes().rev())
            .collect()
    }

    fn decrypt(&self, ciphertext: &[u8]) -> AppResult<String> {
        let reversed = ciphertext.strip_prefix(MARK).unwrap_or_default();
        String::from_utf8(reversed.iter().rev().copied().collect())
            .map_err(|error| anyhow::Error::from(error).into())
    }
}

#[derive(Debug, Default)]
pub struct MemoryConnectors(Table<ConnectorId, (Connector, Vec<u8>)>);

#[async_trait]
impl ConnectorRepository for MemoryConnectors {
    async fn add(&self, connector: &Connector, encrypted_credentials: &[u8]) -> AppResult<()> {
        let row = (connector.clone(), encrypted_credentials.to_vec());
        self.0.put(connector.id.clone(), row);
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &ConnectorId) -> AppResult<Option<Connector>> {
        let found = self.0.get(id).map(|(connector, _)| connector);
        Ok(found.filter(|connector| connector.tenant_id == *tenant))
    }

    async fn credentials(&self, id: &ConnectorId) -> AppResult<Vec<u8>> {
        let row = self.0.get(id);
        row.map(|(_, credentials)| credentials)
            .ok_or_else(|| AppError::not_found("connector not found"))
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Connector>> {
        let rows = self.0.select(|(connector, _)| {
            connector.tenant_id == *tenant && connector.workspace_id == *workspace
        });
        Ok(rows.into_iter().map(|(connector, _)| connector).collect())
    }

    async fn by_slug(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        slug: &str,
    ) -> AppResult<Option<Connector>> {
        let connectors = self.list_for_workspace(tenant, workspace).await?;
        Ok(connectors
            .into_iter()
            .find(|connector| connector.slug == slug))
    }

    async fn update(&self, connector: &Connector) -> AppResult<()> {
        self.0.update_where(
            |(stored, _)| stored.id == connector.id,
            |(stored, _)| *stored = connector.clone(),
        );
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &ConnectorId) -> AppResult<()> {
        self.0
            .retain(|(connector, _)| connector.id != *id || connector.tenant_id != *tenant);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpCall {
    pub endpoint: String,
    pub credentials: String,
    pub tool: String,
    pub arguments: Map<String, Value>,
}

/// Servers with prepared tools and results. Any other endpoint is unreachable.
#[derive(Debug, Default)]
pub struct ScriptedMcpClient {
    servers: Mutex<HashMap<String, Vec<ToolSpec>>>,
    results: Mutex<HashMap<String, String>>,
    calls: Mutex<Vec<McpCall>>,
}

impl ScriptedMcpClient {
    pub fn serve(&self, endpoint: &str, tools: Vec<ToolSpec>) {
        self.servers.lock().insert(endpoint.to_owned(), tools);
    }

    pub fn answer(&self, tool: &str, result: &str) {
        let mut results = self.results.lock();
        results.insert(tool.to_owned(), result.to_owned());
    }

    pub fn calls(&self) -> Vec<McpCall> {
        self.calls.lock().clone()
    }
}

#[async_trait]
impl McpClient for ScriptedMcpClient {
    async fn list_tools(&self, endpoint: &str, _credentials: &str) -> AppResult<Vec<ToolSpec>> {
        let tools = self.servers.lock().get(endpoint).cloned();
        tools.ok_or_else(|| anyhow::anyhow!("unreachable: {endpoint}").into())
    }

    async fn call_tool(
        &self,
        endpoint: &str,
        credentials: &str,
        tool: &str,
        arguments: &Map<String, Value>,
    ) -> AppResult<String> {
        self.list_tools(endpoint, credentials).await?;
        self.calls.lock().push(McpCall {
            endpoint: endpoint.to_owned(),
            credentials: credentials.to_owned(),
            tool: tool.to_owned(),
            arguments: arguments.clone(),
        });
        let result = self.results.lock().get(tool).cloned();
        Ok(result.unwrap_or_else(|| format!("{tool} ok")))
    }
}

#[derive(Debug, Default)]
pub struct MemoryApiKeys(Table<String, ApiKey>);

#[async_trait]
impl ApiKeyRepository for MemoryApiKeys {
    async fn add(&self, key: &ApiKey) -> AppResult<()> {
        self.update(key).await
    }

    async fn by_hash(&self, secret_hash: &str) -> AppResult<Option<ApiKey>> {
        let keys = self.0.select(|key| key.secret_hash == secret_hash);
        Ok(keys.into_iter().next())
    }

    async fn get(&self, user: &UserId, id: &str) -> AppResult<Option<ApiKey>> {
        let found = self.0.get(&id.to_owned());
        Ok(found.filter(|key| key.user_id == *user))
    }

    async fn list_for_user(&self, tenant: &TenantId, user: &UserId) -> AppResult<Vec<ApiKey>> {
        Ok(self
            .0
            .select(|key| key.tenant_id == *tenant && key.user_id == *user))
    }

    async fn update(&self, key: &ApiKey) -> AppResult<()> {
        self.0.put(key.id.clone(), key.clone());
        Ok(())
    }
}
