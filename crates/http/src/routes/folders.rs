//! Folders (folders spec).

use crate::ApiState;
use crate::dto::{DocumentResponse, Time, response};
use crate::extract::{
    Body, Created, Done, Reply, Session, created, done, list, optional_id, reply,
};
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, patch};
use cyberarche_application::use_cases::links::{GraphEdge, GraphNode, GraphScope, LinkGraph};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, UserId, WorkspaceId};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let one = "/api/v1/folders/{folder_id}";
    Router::new()
        .route(
            "/api/v1/workspaces/{workspace_id}/folders",
            get(list_folders).post(create),
        )
        .route(one, patch(rename).delete(delete))
        .route(&format!("{one}/documents"), get(documents))
        .route(&format!("{one}/graph"), get(graph))
        .route(&format!("{one}/graph/inferred"), get(inferred_graph))
}

response!(FolderResponse from Folder {
    id: FolderId,
    workspace_id: WorkspaceId,
    name: String,
    teamspace_id: Option<TeamspaceId>,
    parent_folder_id: Option<FolderId>,
    created_by: UserId,
    created_at: Time,
});

#[derive(Deserialize)]
struct CreateRequest {
    name: String,
    teamspace_id: Option<String>,
    parent_folder_id: Option<String>,
}

async fn create(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<CreateRequest>,
) -> Created<FolderResponse> {
    let teamspace = optional_id(body.teamspace_id);
    let parent = optional_id(body.parent_folder_id);
    let folders = &session.cases.folders;
    let folder = folders.create(&session.caller, &id, &body.name, teamspace, parent);
    created(folder.await?)
}

async fn list_folders(session: Session, Path(id): Path<WorkspaceId>) -> Reply<Vec<FolderResponse>> {
    let folders = &session.cases.folders;
    list(folders.list_for_workspace(&session.caller, &id).await?)
}

#[derive(Deserialize)]
struct RenameRequest {
    name: String,
}

async fn rename(
    session: Session,
    Path(id): Path<FolderId>,
    Body(body): Body<RenameRequest>,
) -> Reply<FolderResponse> {
    let folders = &session.cases.folders;
    reply(folders.rename(&session.caller, &id, &body.name).await?)
}

async fn delete(session: Session, Path(id): Path<FolderId>) -> Done {
    session.cases.folders.delete(&session.caller, &id).await?;
    done()
}

async fn documents(session: Session, Path(id): Path<FolderId>) -> Reply<Vec<DocumentResponse>> {
    let documents = &session.cases.documents;
    list(documents.list_for_folder(&session.caller, &id).await?)
}

response!(NodeResponse from GraphNode {
    id: DocumentId,
    title: String,
});

response!(EdgeResponse from GraphEdge {
    source: DocumentId,
    target: DocumentId,
    #[serde(rename = "type")]
    kind: String,
    confidence: i64,
    evidence: String,
    inferred: bool,
});

/// How documents link to each other.
#[derive(Serialize)]
pub struct GraphResponse {
    nodes: Vec<NodeResponse>,
    edges: Vec<EdgeResponse>,
}

impl From<LinkGraph> for GraphResponse {
    fn from(graph: LinkGraph) -> Self {
        Self {
            nodes: graph.nodes.into_iter().map(Into::into).collect(),
            edges: graph.edges.into_iter().map(Into::into).collect(),
        }
    }
}

pub async fn link_graph(session: Session, scope: GraphScope) -> Reply<GraphResponse> {
    let links = &session.cases.links;
    reply(links.graph(&session.caller, &scope).await?)
}

/// Adds the relationships that the language model finds.
pub async fn inferred_link_graph(session: Session, scope: GraphScope) -> Reply<GraphResponse> {
    let links = &session.cases.links;
    reply(links.inferred_graph(&session.caller, &scope).await?)
}

async fn graph(session: Session, Path(id): Path<FolderId>) -> Reply<GraphResponse> {
    link_graph(session, GraphScope::Folder(id)).await
}

async fn inferred_graph(session: Session, Path(id): Path<FolderId>) -> Reply<GraphResponse> {
    inferred_link_graph(session, GraphScope::Folder(id)).await
}
