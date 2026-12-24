//! Invitations, share links and comments (permissions-sharing spec).

use crate::ApiState;
use crate::dto::{DocumentResponse, OptionalTime, Time};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list, reply};
use crate::lax;
use axum::extract::Path;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentGrant, Role, WorkspaceMembership};
use cyberarche_domain::sharing::{Comment, ShareLink, SharePermission};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let document = Router::new()
        .route("/grants", get(list_grants).post(grant))
        .route("/grants/{user_id}", delete(remove_grant))
        .route("/share-links", get(list_links).post(create_link))
        .route("/share-links/{link_id}", delete(revoke_link))
        .route("/comments", get(list_comments).post(add_comment))
        .route("/comments/{comment_id}/resolve", post(resolve_comment));
    Router::new()
        .route("/api/v1/workspaces/{workspace_id}/invites", post(invite))
        .route("/api/v1/shared", get(shared_with_me))
        .route("/api/v1/share-links/{link_id}/open", post(open_link))
        .nest("/api/v1/documents/{document_id}", document)
}

#[derive(Deserialize)]
struct InviteRequest {
    user_id: UserId,
    role: Role,
}

#[derive(Serialize)]
struct GrantResponse {
    user_id: UserId,
    role: Role,
    granted_at: Time,
}

impl From<WorkspaceMembership> for GrantResponse {
    fn from(membership: WorkspaceMembership) -> Self {
        Self {
            user_id: membership.user_id,
            role: membership.role,
            granted_at: membership.granted_at.into(),
        }
    }
}

impl From<DocumentGrant> for GrantResponse {
    fn from(grant: DocumentGrant) -> Self {
        Self {
            user_id: grant.user_id,
            role: grant.role,
            granted_at: grant.granted_at.into(),
        }
    }
}

async fn invite(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<InviteRequest>,
) -> Created<GrantResponse> {
    let sharing = &session.cases.sharing;
    let invited = sharing.invite_to_workspace(&session.caller, &id, body.user_id, body.role);
    created(invited.await?)
}

async fn grant(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<InviteRequest>,
) -> Created<GrantResponse> {
    let sharing = &session.cases.sharing;
    let granted = sharing.grant_on_document(&session.caller, &id, body.user_id, body.role);
    created(granted.await?)
}

async fn list_grants(session: Session, Path(id): Path<DocumentId>) -> Reply<Vec<GrantResponse>> {
    let sharing = &session.cases.sharing;
    list(sharing.list_document_grants(&session.caller, &id).await?)
}

async fn remove_grant(session: Session, Path((id, user)): Path<(DocumentId, UserId)>) -> Done {
    let sharing = &session.cases.sharing;
    let removed = sharing.remove_document_grant(&session.caller, &id, &user);
    removed.await?;
    done()
}

async fn shared_with_me(session: Session) -> Reply<Vec<DocumentResponse>> {
    list(
        session
            .cases
            .sharing
            .list_shared_with_me(&session.caller)
            .await?,
    )
}

#[derive(Serialize)]
struct LinkResponse {
    id: ShareLinkId,
    document_id: DocumentId,
    permission: SharePermission,
    created_at: Time,
    expires_at: OptionalTime,
    revoked: bool,
}

impl From<ShareLink> for LinkResponse {
    fn from(link: ShareLink) -> Self {
        Self {
            id: link.id,
            document_id: link.document_id,
            permission: link.permission,
            created_at: link.created_at.into(),
            expires_at: link.expires_at.into(),
            revoked: link.revoked_at.is_some(),
        }
    }
}

#[derive(Deserialize)]
struct CreateLinkRequest {
    permission: SharePermission,
    #[serde(default, deserialize_with = "lax::optional_time")]
    expires_at: Option<DateTime<Utc>>,
}

async fn create_link(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<CreateLinkRequest>,
) -> Created<LinkResponse> {
    let sharing = &session.cases.sharing;
    let link = sharing.create_share_link(&session.caller, &id, body.permission, body.expires_at);
    created(link.await?)
}

async fn list_links(session: Session, Path(id): Path<DocumentId>) -> Reply<Vec<LinkResponse>> {
    list(
        session
            .cases
            .sharing
            .list_share_links(&session.caller, &id)
            .await?,
    )
}

async fn revoke_link(
    session: Session,
    Path((id, link)): Path<(DocumentId, ShareLinkId)>,
) -> Reply<LinkResponse> {
    let sharing = &session.cases.sharing;
    reply(
        sharing
            .revoke_share_link(&session.caller, &id, &link)
            .await?,
    )
}

#[derive(Serialize)]
struct OpenedResponse {
    document_id: DocumentId,
    title: String,
}

async fn open_link(session: Session, Path(link): Path<ShareLinkId>) -> Reply<OpenedResponse> {
    let sharing = &session.cases.sharing;
    let document = sharing.open_share_link(&session.caller, &link).await?;
    Ok(Json(OpenedResponse {
        document_id: document.id,
        title: document.title,
    }))
}

#[derive(Deserialize)]
struct CommentRequest {
    block_id: String,
    body: String,
}

#[derive(Serialize)]
struct CommentResponse {
    id: String,
    block_id: String,
    author_id: UserId,
    body: String,
    created_at: Time,
    resolved: bool,
}

impl From<Comment> for CommentResponse {
    fn from(comment: Comment) -> Self {
        Self {
            id: comment.id,
            block_id: comment.block_id,
            author_id: comment.author_id,
            body: comment.body,
            created_at: comment.created_at.into(),
            resolved: comment.resolved_at.is_some(),
        }
    }
}

async fn add_comment(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<CommentRequest>,
) -> Created<CommentResponse> {
    let sharing = &session.cases.sharing;
    let comment = sharing.add_comment(&session.caller, &id, &body.block_id, &body.body);
    created(comment.await?)
}

async fn list_comments(
    session: Session,
    Path(id): Path<DocumentId>,
) -> Reply<Vec<CommentResponse>> {
    list(
        session
            .cases
            .sharing
            .list_comments(&session.caller, &id)
            .await?,
    )
}

async fn resolve_comment(
    session: Session,
    Path((id, comment)): Path<(DocumentId, String)>,
) -> Reply<CommentResponse> {
    let sharing = &session.cases.sharing;
    reply(
        sharing
            .resolve_comment(&session.caller, &id, &comment)
            .await?,
    )
}
