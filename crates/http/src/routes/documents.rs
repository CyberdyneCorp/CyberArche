//! Documents and their place in the workspace (documents and folders specs).

use crate::ApiState;
use crate::dto::{DocumentResponse, DocumentWithRoleResponse, response};
use crate::extract::{
    Body, Created, Params, Reply, Session, Upload, created, list, optional_id, reply,
};
use crate::lax;
use axum::extract::Path;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use cyberarche_application::use_cases::documents::{CreateDocument, PathCrumb};
use cyberarche_application::use_cases::search::SearchHit;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, WorkspaceId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn routes() -> Router<ApiState> {
    let one = Router::new()
        .route("/path", get(path))
        .route("/backlinks", get(backlinks))
        .route("/blocks", get(blocks))
        .route("/title", patch(retitle))
        .route("/move", post(move_to))
        .route("/location", post(place))
        .route("/restore", post(restore))
        .route("/trash", delete(purge));
    let workspace = Router::new()
        .route("/import", post(import))
        .route("/private", get(list_private))
        .route("/trash", get(list_trash))
        .route("/search", get(search_titles))
        .route("/search/content", get(search_content));
    Router::new()
        .route("/api/v1/documents", get(children).post(create))
        .route("/api/v1/documents/{document_id}", get(read).delete(trash))
        .nest("/api/v1/documents/{document_id}", one)
        .nest("/api/v1/workspaces/{workspace_id}", workspace)
}

#[derive(Deserialize)]
struct CreateRequest {
    workspace_id: WorkspaceId,
    #[serde(default)]
    title: String,
    parent_id: Option<String>,
    teamspace_id: Option<String>,
}

async fn create(session: Session, Body(body): Body<CreateRequest>) -> Created<DocumentResponse> {
    let new = CreateDocument {
        workspace_id: body.workspace_id,
        title: body.title,
        parent_id: optional_id(body.parent_id),
        teamspace_id: optional_id(body.teamspace_id),
    };
    created(session.cases.documents.create(&session.caller, new).await?)
}

async fn read(session: Session, Path(id): Path<DocumentId>) -> Reply<DocumentWithRoleResponse> {
    let documents = &session.cases.documents;
    reply(documents.get_with_role(&session.caller, &id).await?)
}

response!(CrumbResponse from PathCrumb {
    kind: &'static str,
    id: String,
    label: String,
});

/// From the workspace down to the document itself.
async fn path(session: Session, Path(id): Path<DocumentId>) -> Reply<Vec<CrumbResponse>> {
    list(session.cases.documents.path(&session.caller, &id).await?)
}

async fn backlinks(session: Session, Path(id): Path<DocumentId>) -> Reply<Vec<DocumentResponse>> {
    list(session.cases.links.backlinks(&session.caller, &id).await?)
}

#[derive(Serialize)]
struct BlocksResponse {
    blocks: Vec<Value>,
}

async fn blocks(session: Session, Path(id): Path<DocumentId>) -> Reply<BlocksResponse> {
    let realtime = &session.cases.realtime;
    let blocks = realtime.read_blocks(&session.caller, &id).await?;
    Ok(Json(BlocksResponse { blocks }))
}

#[derive(Deserialize)]
struct ChildrenQuery {
    workspace_id: WorkspaceId,
    parent_id: Option<String>,
}

async fn children(
    session: Session,
    Params(query): Params<ChildrenQuery>,
) -> Reply<Vec<DocumentResponse>> {
    let parent: Option<DocumentId> = optional_id(query.parent_id);
    let documents = &session.cases.documents;
    let children = documents.children(&session.caller, &query.workspace_id, parent.as_ref());
    list(children.await?)
}

#[derive(Deserialize)]
struct RetitleRequest {
    title: String,
}

async fn retitle(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<RetitleRequest>,
) -> Reply<DocumentResponse> {
    let documents = &session.cases.documents;
    reply(documents.retitle(&session.caller, &id, &body.title).await?)
}

#[derive(Deserialize)]
struct MoveRequest {
    parent_id: Option<String>,
    #[serde(default, deserialize_with = "lax::int")]
    position: i32,
}

async fn move_to(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<MoveRequest>,
) -> Reply<DocumentResponse> {
    let parent = optional_id(body.parent_id);
    let documents = &session.cases.documents;
    let moved = documents.move_to(&session.caller, &id, parent, body.position);
    reply(moved.await?)
}

/// A folder, a teamspace, or neither for the private space.
#[derive(Deserialize)]
struct PlaceRequest {
    folder_id: Option<String>,
    teamspace_id: Option<String>,
}

async fn place(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<PlaceRequest>,
) -> Reply<DocumentResponse> {
    let (documents, caller) = (&session.cases.documents, &session.caller);
    let folder: Option<FolderId> = optional_id(body.folder_id);
    let teamspace: Option<TeamspaceId> = optional_id(body.teamspace_id);
    let placed = match (folder, teamspace) {
        (Some(folder), _) => documents.place_in_folder(caller, &id, &folder).await?,
        (None, Some(teamspace)) => documents.move_to_teamspace(caller, &id, &teamspace).await?,
        (None, None) => documents.move_to_private(caller, &id).await?,
    };
    reply(placed)
}

async fn trash(session: Session, Path(id): Path<DocumentId>) -> Reply<DocumentResponse> {
    reply(session.cases.documents.trash(&session.caller, &id).await?)
}

async fn restore(session: Session, Path(id): Path<DocumentId>) -> Reply<DocumentResponse> {
    reply(
        session
            .cases
            .documents
            .restore(&session.caller, &id)
            .await?,
    )
}

#[derive(Serialize)]
struct PurgeResponse {
    /// The document and everything below it.
    purged: Vec<DocumentId>,
}

/// Deletes a trashed document for good.
async fn purge(session: Session, Path(id): Path<DocumentId>) -> Reply<PurgeResponse> {
    let purged = session.cases.documents.purge(&session.caller, &id).await?;
    Ok(Json(PurgeResponse { purged }))
}

async fn import(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Upload(file): Upload,
) -> Created<Vec<DocumentResponse>> {
    let import = &session.cases.document_import;
    let imported = import.import_upload(&session.caller, &id, &file.filename, file.content);
    let imported = imported.await?.into_iter();
    created(imported.map(DocumentResponse::from).collect::<Vec<_>>())
}

async fn list_private(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<DocumentResponse>> {
    list(
        session
            .cases
            .documents
            .list_private(&session.caller, &id)
            .await?,
    )
}

async fn list_trash(session: Session, Path(id): Path<WorkspaceId>) -> Reply<Vec<DocumentResponse>> {
    list(
        session
            .cases
            .documents
            .list_trashed(&session.caller, &id)
            .await?,
    )
}

#[derive(Deserialize)]
struct SearchQuery {
    /// Empty finds every document the caller may read.
    #[serde(default)]
    q: String,
    #[serde(default, deserialize_with = "lax::optional_int")]
    limit: Option<usize>,
}

async fn search_titles(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Params(query): Params<SearchQuery>,
) -> Reply<Vec<DocumentResponse>> {
    let documents = &session.cases.documents;
    let limit = query.limit.unwrap_or(50);
    let found = documents.search_in_workspace(&session.caller, &id, &query.q, limit);
    list(found.await?)
}

#[derive(Serialize)]
struct HitResponse {
    id: DocumentId,
    title: String,
    /// Where it was found: "title" or "content".
    field: &'static str,
    snippet: String,
}

impl From<SearchHit> for HitResponse {
    fn from(hit: SearchHit) -> Self {
        Self {
            id: hit.document.id,
            title: hit.document.title,
            field: hit.field,
            snippet: hit.snippet,
        }
    }
}

async fn search_content(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Params(query): Params<SearchQuery>,
) -> Reply<Vec<HitResponse>> {
    let limit = query.limit.unwrap_or(20);
    let search = &session.cases.search;
    list(search.search(&session.caller, &id, &query.q, limit).await?)
}
