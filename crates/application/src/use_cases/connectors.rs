//! Connectors to external MCP servers (external-mcp-connectors spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::llm::ToolSpec;
use crate::ports::mcp::{ConnectorRepository, McpClient, SecretBox};
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::connectors::{Connector, slugify, split_qualified};
use cyberarche_domain::ids::{ConnectorId, DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct NewConnector {
    pub name: String,
    pub endpoint: String,
    pub credentials: String,
    /// Limits the connector to one document.
    pub document_id: Option<DocumentId>,
}

/// What decides which connectors are active.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConnectorSession<'a> {
    pub document: Option<&'a DocumentId>,
    /// The connectors the session opted in to; `None` allows all.
    pub allowed: Option<&'a HashSet<ConnectorId>>,
}

impl ConnectorSession<'_> {
    fn activates(&self, connector: &Connector) -> bool {
        let in_scope = match self.document {
            Some(document) => connector.active_for(document),
            None => connector.document_id.is_none(),
        };
        connector.enabled
            && in_scope
            && self
                .allowed
                .is_none_or(|allowed| allowed.contains(&connector.id))
    }
}

pub struct ConnectorUseCases {
    pub connectors: Arc<dyn ConnectorRepository>,
    pub client: Arc<dyn McpClient>,
    pub secrets: Arc<dyn SecretBox>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl ConnectorUseCases {
    /// Registers a server after a successful handshake. Only owners may. The
    /// credentials are stored encrypted and never returned.
    pub async fn register(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        new: NewConnector,
    ) -> AppResult<Connector> {
        self.access
            .require_workspace(caller, workspace, Role::Owner)
            .await?;
        let slug = slugify(&new.name)?;
        let taken = self
            .connectors
            .by_slug(&caller.tenant_id, workspace, &slug)
            .await?;
        if taken.is_some() {
            let message = format!("a connector named '{slug}' already exists here");
            return Err(AppError::conflict(&message));
        }
        if let Err(error) = self
            .client
            .list_tools(&new.endpoint, &new.credentials)
            .await
        {
            // The cause stays in the log: returning it would let a caller probe
            // internal hosts and ports.
            tracing::warn!(%workspace, %error, "MCP handshake failed");
            return Err(AppError::validation(
                "MCP handshake failed: the endpoint is unreachable or not a valid MCP server",
            ));
        }
        let connector = Connector {
            id: self.ids.new_id().into(),
            tenant_id: caller.tenant_id.clone(),
            workspace_id: workspace.clone(),
            name: new.name,
            slug,
            endpoint: new.endpoint,
            enabled: true,
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            document_id: new.document_id,
        };
        let credentials = self.secrets.encrypt(&new.credentials);
        self.connectors.add(&connector, &credentials).await?;
        Ok(connector)
    }

    pub async fn list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Connector>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.connectors
            .list_for_workspace(&caller.tenant_id, workspace)
            .await
    }

    pub async fn set_enabled(
        &self,
        caller: &CallerContext,
        id: &ConnectorId,
        enabled: bool,
    ) -> AppResult<Connector> {
        let connector = self.require_owned(caller, id).await?;
        let updated = Connector {
            enabled,
            ..connector
        };
        self.connectors.update(&updated).await?;
        Ok(updated)
    }

    pub async fn remove(&self, caller: &CallerContext, id: &ConnectorId) -> AppResult<()> {
        self.require_owned(caller, id).await?;
        self.connectors.delete(&caller.tenant_id, id).await
    }

    /// The tools of the active connectors, with names qualified by connector.
    pub async fn tools(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        session: ConnectorSession<'_>,
    ) -> AppResult<Vec<ToolSpec>> {
        let mut specs = Vec::new();
        for connector in self.list(caller, workspace).await? {
            if !session.activates(&connector) {
                continue;
            }
            let credentials = self.credentials(&connector).await?;
            let tools = self
                .client
                .list_tools(&connector.endpoint, &credentials)
                .await?;
            specs.extend(tools.into_iter().map(|tool| ToolSpec {
                name: connector.qualified(&tool.name),
                description: format!("[external: {}] {}", connector.name, tool.description),
                parameters: tool.parameters,
            }));
        }
        Ok(specs)
    }

    /// Calls a qualified tool, if its connector is active in this session.
    pub async fn call(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        qualified_name: &str,
        arguments: &Map<String, Value>,
        session: ConnectorSession<'_>,
    ) -> AppResult<String> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let Some((slug, tool)) = split_qualified(qualified_name) else {
            let message = format!("not a connector-qualified tool: {qualified_name}");
            return Err(AppError::validation(&message));
        };
        let connector = self
            .connectors
            .by_slug(&caller.tenant_id, workspace, slug)
            .await?
            .filter(|connector| session.activates(connector))
            .ok_or_else(|| {
                AppError::not_found(&format!("no active connector '{slug}' for this session"))
            })?;
        let credentials = self.credentials(&connector).await?;
        self.client
            .call_tool(&connector.endpoint, &credentials, tool, arguments)
            .await
    }

    async fn credentials(&self, connector: &Connector) -> AppResult<String> {
        let encrypted = self.connectors.credentials(&connector.id).await?;
        self.secrets.decrypt(&encrypted)
    }

    async fn require_owned(
        &self,
        caller: &CallerContext,
        id: &ConnectorId,
    ) -> AppResult<Connector> {
        let connector = self
            .connectors
            .get(&caller.tenant_id, id)
            .await?
            .ok_or_else(|| AppError::not_found("connector not found"))?;
        self.access
            .require_workspace(caller, &connector.workspace_id, Role::Owner)
            .await?;
        Ok(connector)
    }
}
