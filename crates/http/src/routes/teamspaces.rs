//! Teamspaces and favorites (teamspaces and favorites specs).

use super::folders::{GraphResponse, inferred_link_graph, link_graph};
use crate::ApiState;
use crate::dto::{DocumentResponse, Time, response};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list};
use axum::Router;
use axum::extract::Path;
use axum::routing::{delete, get};
use cyberarche_application::use_cases::links::GraphScope;
use cyberarche_domain::ids::{DocumentId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use serde::Deserialize;

pub fn routes() -> Router<ApiState> {
    let one = "/api/v1/teamspaces/{teamspace_id}";
    Router::new()
        .route(
            "/api/v1/workspaces/{workspace_id}/teamspaces",
            get(list_teamspaces).post(create),
        )
        .route(one, delete(remove))
        .route(&format!("{one}/documents"), get(documents))
        .route(&format!("{one}/graph"), get(graph))
        .route(&format!("{one}/graph/inferred"), get(inferred_graph))
        .route(&format!("{one}/members"), get(members).post(add_member))
        .route(&format!("{one}/members/{{user_id}}"), delete(remove_member))
        .route("/api/v1/favorites", get(favorites).post(add_favorite))
        .route("/api/v1/favorites/{document_id}", delete(remove_favorite))
}

response!(TeamspaceResponse from Teamspace {
    id: TeamspaceId,
    workspace_id: WorkspaceId,
    name: String,
    icon: String,
    created_at: Time,
});

#[derive(Deserialize)]
struct CreateRequest {
    name: String,
    #[serde(default = "default_icon")]
    icon: String,
}

fn default_icon() -> String {
    "T".to_owned()
}

async fn create(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<CreateRequest>,
) -> Created<TeamspaceResponse> {
    let teamspaces = &session.cases.teamspaces;
    let teamspace = teamspaces.create(&session.caller, &id, &body.name, &body.icon);
    created(teamspace.await?)
}

async fn list_teamspaces(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<TeamspaceResponse>> {
    list(session.cases.teamspaces.list(&session.caller, &id).await?)
}

async fn remove(session: Session, Path(id): Path<TeamspaceId>) -> Done {
    session
        .cases
        .teamspaces
        .delete(&session.caller, &id)
        .await?;
    done()
}

async fn documents(session: Session, Path(id): Path<TeamspaceId>) -> Reply<Vec<DocumentResponse>> {
    list(
        session
            .cases
            .teamspaces
            .documents(&session.caller, &id)
            .await?,
    )
}

async fn graph(session: Session, Path(id): Path<TeamspaceId>) -> Reply<GraphResponse> {
    link_graph(session, GraphScope::Teamspace(id)).await
}

async fn inferred_graph(session: Session, Path(id): Path<TeamspaceId>) -> Reply<GraphResponse> {
    inferred_link_graph(session, GraphScope::Teamspace(id)).await
}

response!(MemberResponse from TeamspaceMembership {
    user_id: UserId,
    role: Role,
    granted_at: Time,
});

async fn members(session: Session, Path(id): Path<TeamspaceId>) -> Reply<Vec<MemberResponse>> {
    list(
        session
            .cases
            .teamspaces
            .members(&session.caller, &id)
            .await?,
    )
}

#[derive(Deserialize)]
struct AddMemberRequest {
    user_id: UserId,
    role: Role,
}

async fn add_member(
    session: Session,
    Path(id): Path<TeamspaceId>,
    Body(body): Body<AddMemberRequest>,
) -> Created<MemberResponse> {
    let teamspaces = &session.cases.teamspaces;
    let member = teamspaces.add_member(&session.caller, &id, body.user_id, body.role);
    created(member.await?)
}

async fn remove_member(session: Session, Path((id, user)): Path<(TeamspaceId, UserId)>) -> Done {
    let teamspaces = &session.cases.teamspaces;
    teamspaces
        .remove_member(&session.caller, &id, &user)
        .await?;
    done()
}

async fn favorites(session: Session) -> Reply<Vec<DocumentResponse>> {
    list(session.cases.favorites.list(&session.caller).await?)
}

#[derive(Deserialize)]
struct FavoriteRequest {
    document_id: DocumentId,
}

async fn add_favorite(session: Session, Body(body): Body<FavoriteRequest>) -> Done {
    let favorites = &session.cases.favorites;
    favorites.add(&session.caller, &body.document_id).await?;
    done()
}

async fn remove_favorite(session: Session, Path(id): Path<DocumentId>) -> Done {
    session.cases.favorites.remove(&session.caller, &id).await?;
    done()
}
