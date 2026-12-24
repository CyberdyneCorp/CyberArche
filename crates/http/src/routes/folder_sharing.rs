//! Sharing folders, and who has access to an item (permissions-sharing spec).

use super::folders::FolderWithRoleResponse;
use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list};
use axum::Router;
use axum::extract::Path;
use axum::routing::{delete, get};
use cyberarche_application::use_cases::access_list::{AccessSource, PersonAccess};
use cyberarche_domain::ids::{DocumentId, FolderId, UserId};
use cyberarche_domain::memberships::{FolderGrant, Role};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let folder = Router::new()
        .route("/grants", get(list_grants).post(grant))
        .route("/grants/{user_id}", delete(remove_grant))
        .route("/access", get(folder_access));
    Router::new()
        .route("/api/v1/shared/folders", get(shared_with_me))
        .route(
            "/api/v1/documents/{document_id}/access",
            get(document_access),
        )
        .nest("/api/v1/folders/{folder_id}", folder)
}

#[derive(Deserialize)]
struct GrantRequest {
    user_id: UserId,
    role: Role,
}

response!(FolderGrantResponse from FolderGrant {
    user_id: UserId,
    role: Role,
    granted_by: UserId,
    granted_at: Time,
});

async fn grant(
    session: Session,
    Path(id): Path<FolderId>,
    Body(body): Body<GrantRequest>,
) -> Created<FolderGrantResponse> {
    let sharing = &session.cases.folder_sharing;
    let granted = sharing.grant(&session.caller, &id, body.user_id, body.role);
    created(granted.await?)
}

async fn list_grants(
    session: Session,
    Path(id): Path<FolderId>,
) -> Reply<Vec<FolderGrantResponse>> {
    let sharing = &session.cases.folder_sharing;
    list(sharing.list_grants(&session.caller, &id).await?)
}

async fn remove_grant(session: Session, Path((id, user)): Path<(FolderId, UserId)>) -> Done {
    let sharing = &session.cases.folder_sharing;
    sharing.remove_grant(&session.caller, &id, &user).await?;
    done()
}

async fn shared_with_me(session: Session) -> Reply<Vec<FolderWithRoleResponse>> {
    let sharing = &session.cases.folder_sharing;
    list(sharing.list_shared_with_me(&session.caller).await?)
}

response!(SourceResponse from AccessSource {
    kind: &'static str,
    id: String,
    /// Null when the caller cannot read the source, and for links.
    name: Option<String>,
    role: Role,
});

/// A person with the strongest role they have and everything that gives them one.
#[derive(Serialize)]
struct AccessResponse {
    user_id: UserId,
    role: Role,
    sources: Vec<SourceResponse>,
}

impl From<PersonAccess> for AccessResponse {
    fn from(person: PersonAccess) -> Self {
        Self {
            user_id: person.user_id,
            role: person.role,
            sources: person.sources.into_iter().map(Into::into).collect(),
        }
    }
}

async fn folder_access(session: Session, Path(id): Path<FolderId>) -> Reply<Vec<AccessResponse>> {
    let access = &session.cases.access_list;
    list(access.for_folder(&session.caller, &id).await?)
}

async fn document_access(
    session: Session,
    Path(id): Path<DocumentId>,
) -> Reply<Vec<AccessResponse>> {
    let access = &session.cases.access_list;
    list(access.for_document(&session.caller, &id).await?)
}
