//! Folders (folders spec).

use crate::ApiState;
use crate::dto::{DocumentResponse, Time, response};
use crate::extract::{
    Body, Created, Done, Reply, Session, created, done, list, optional_id, reply,
};
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, post};
use cyberarche_application::AppError;
use cyberarche_application::use_cases::links::{GraphEdge, GraphNode, GraphScope, LinkGraph};
use cyberarche_application::use_cases::placement::Target;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let one = "/api/v1/folders/{folder_id}";
    Router::new()
        .route(
            "/api/v1/workspaces/{workspace_id}/folders",
            get(list_folders).post(create),
        )
        .route(one, get(read).patch(rename).delete(delete))
        .route(&format!("{one}/folders"), get(children))
        .route(&format!("{one}/location"), post(place))
        .route(&format!("{one}/documents"), get(documents))
        .route(&format!("{one}/graph"), get(graph))
        .route(&format!("{one}/graph/inferred"), get(inferred_graph))
}

#[derive(Serialize)]
pub struct FolderResponse {
    id: FolderId,
    workspace_id: WorkspaceId,
    name: String,
    teamspace_id: Option<TeamspaceId>,
    parent_folder_id: Option<FolderId>,
    /// Whose private folder it is; null in a teamspace.
    owner_id: Option<UserId>,
    created_by: UserId,
    created_at: Time,
}

impl From<Folder> for FolderResponse {
    fn from(folder: Folder) -> Self {
        Self {
            owner_id: folder.private_owner().cloned(),
            id: folder.id,
            workspace_id: folder.workspace_id,
            name: folder.name,
            teamspace_id: folder.teamspace_id,
            parent_folder_id: folder.parent_folder_id,
            created_by: folder.created_by,
            created_at: folder.created_at.into(),
        }
    }
}

/// A folder with the caller's own role on it.
#[derive(Serialize)]
pub struct FolderWithRoleResponse {
    #[serde(flatten)]
    folder: FolderResponse,
    role: Role,
}

impl From<(Folder, Role)> for FolderWithRoleResponse {
    fn from((folder, role): (Folder, Role)) -> Self {
        Self {
            folder: folder.into(),
            role,
        }
    }
}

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

async fn list_folders(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<FolderWithRoleResponse>> {
    let folders = &session.cases.folders;
    list(folders.list_for_workspace(&session.caller, &id).await?)
}

async fn read(session: Session, Path(id): Path<FolderId>) -> Reply<FolderWithRoleResponse> {
    let folders = &session.cases.folders;
    reply(folders.get_with_role(&session.caller, &id).await?)
}

async fn children(
    session: Session,
    Path(id): Path<FolderId>,
) -> Reply<Vec<FolderWithRoleResponse>> {
    let folders = &session.cases.folders;
    list(folders.children(&session.caller, &id).await?)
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

/// A folder, a teamspace, or neither for the private space.
#[derive(Deserialize)]
struct PlaceRequest {
    parent_folder_id: Option<String>,
    teamspace_id: Option<String>,
}

async fn place(
    session: Session,
    Path(id): Path<FolderId>,
    Body(body): Body<PlaceRequest>,
) -> Reply<FolderResponse> {
    let parent: Option<FolderId> = optional_id(body.parent_folder_id);
    let teamspace: Option<TeamspaceId> = optional_id(body.teamspace_id);
    if parent.is_some() && teamspace.is_some() {
        let message = "give either a parent folder or a teamspace";
        return Err(AppError::validation(message).into());
    }
    let target = Target::folder_or_teamspace(parent, teamspace);
    let folders = &session.cases.folders;
    reply(folders.place(&session.caller, &id, &target).await?)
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
