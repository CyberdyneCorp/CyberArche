//! External MCP servers of a workspace (mcp-connectors spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{
    Body, Created, Done, Reply, Session, created, done, list, optional_id, reply,
};
use crate::lax;
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, patch};
use cyberarche_application::ports::llm::ToolSpec;
use cyberarche_application::use_cases::connectors::{ConnectorSession, NewConnector};
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::ids::{ConnectorId, UserId, WorkspaceId};
use serde::Deserialize;

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/connectors";
    let one = patch(set_enabled).delete(remove);
    Router::new()
        .route(base, get(list_connectors).post(register))
        .route(&format!("{base}/tools"), get(tools))
        .route(&format!("{base}/{{connector_id}}"), one)
}

response!(
    /// Without the credentials, which are never shown again.
    ConnectorResponse from Connector {
        id: ConnectorId,
        name: String,
        slug: String,
        endpoint: String,
        enabled: bool,
        created_by: UserId,
        created_at: Time,
    }
);

response!(ToolResponse from ToolSpec {
    name: String,
    description: String,
});

#[derive(Deserialize)]
struct RegisterRequest {
    name: String,
    endpoint: String,
    #[serde(default)]
    credentials: String,
    /// Limits the connector to one document.
    document_id: Option<String>,
}

async fn register(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<RegisterRequest>,
) -> Created<ConnectorResponse> {
    let new = NewConnector {
        name: body.name,
        endpoint: body.endpoint,
        credentials: body.credentials,
        document_id: optional_id(body.document_id),
    };
    created(
        session
            .cases
            .connectors
            .register(&session.caller, &id, new)
            .await?,
    )
}

async fn list_connectors(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<ConnectorResponse>> {
    list(session.cases.connectors.list(&session.caller, &id).await?)
}

async fn tools(session: Session, Path(id): Path<WorkspaceId>) -> Reply<Vec<ToolResponse>> {
    let everywhere = ConnectorSession {
        document: None,
        allowed: None,
    };
    let connectors = &session.cases.connectors;
    list(connectors.tools(&session.caller, &id, everywhere).await?)
}

#[derive(Deserialize)]
struct SetEnabledRequest {
    #[serde(deserialize_with = "lax::flag")]
    enabled: bool,
}

async fn set_enabled(
    session: Session,
    Path((_, id)): Path<(WorkspaceId, ConnectorId)>,
    Body(body): Body<SetEnabledRequest>,
) -> Reply<ConnectorResponse> {
    let connectors = &session.cases.connectors;
    let changed = connectors.set_enabled(&session.caller, &id, body.enabled);
    reply(changed.await?)
}

async fn remove(session: Session, Path((_, id)): Path<(WorkspaceId, ConnectorId)>) -> Done {
    session
        .cases
        .connectors
        .remove(&session.caller, &id)
        .await?;
    done()
}
