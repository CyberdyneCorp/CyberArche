//! Workspaces, their members and the chat about their content.

use super::agent::{Turn, chat_turns};
use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list, reply};
use crate::lax;
use axum::extract::Path;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use cyberarche_application::use_cases::members::WorkspaceMember;
use cyberarche_application::use_cases::workspace_chat::ChatSource;
use cyberarche_domain::ids::{DocumentId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use cyberarche_domain::workspaces::Workspace;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let one = "/api/v1/workspaces/{workspace_id}";
    let member = patch(set_role).delete(remove_member);
    Router::new()
        .route("/api/v1/workspaces", get(list_workspaces).post(create))
        .route(one, get(read))
        .route(&format!("{one}/members"), get(members))
        .route(&format!("{one}/members/{{user_id}}"), member)
        .route(&format!("{one}/chat"), post(chat))
}

response!(WorkspaceResponse from Workspace {
    id: WorkspaceId,
    name: String,
    created_by: UserId,
    created_at: Time,
    rag_project_slug: Option<String>,
});

#[derive(Deserialize)]
struct CreateRequest {
    #[serde(deserialize_with = "lax::text::<_, 200>")]
    name: String,
}

async fn create(session: Session, Body(body): Body<CreateRequest>) -> Created<WorkspaceResponse> {
    let workspaces = &session.cases.workspaces;
    created(workspaces.create(&session.caller, &body.name).await?)
}

async fn list_workspaces(session: Session) -> Reply<Vec<WorkspaceResponse>> {
    list(session.cases.workspaces.list(&session.caller).await?)
}

async fn read(session: Session, Path(id): Path<WorkspaceId>) -> Reply<WorkspaceResponse> {
    reply(session.cases.workspaces.get(&session.caller, &id).await?)
}

#[derive(Serialize)]
struct MemberResponse {
    user_id: UserId,
    role: Role,
    granted_at: Time,
    email: Option<String>,
    avatar_url: Option<String>,
}

impl From<WorkspaceMember> for MemberResponse {
    fn from(member: WorkspaceMember) -> Self {
        Self {
            email: member.email,
            avatar_url: member.avatar_url,
            ..member.membership.into()
        }
    }
}

impl From<WorkspaceMembership> for MemberResponse {
    fn from(membership: WorkspaceMembership) -> Self {
        Self {
            user_id: membership.user_id,
            role: membership.role,
            granted_at: membership.granted_at.into(),
            email: None,
            avatar_url: None,
        }
    }
}

async fn members(session: Session, Path(id): Path<WorkspaceId>) -> Reply<Vec<MemberResponse>> {
    list(
        session
            .cases
            .members
            .list_members(&session.caller, &id)
            .await?,
    )
}

#[derive(Deserialize)]
struct RoleRequest {
    role: Role,
}

async fn set_role(
    session: Session,
    Path((id, user)): Path<(WorkspaceId, UserId)>,
    Body(body): Body<RoleRequest>,
) -> Reply<MemberResponse> {
    let members = &session.cases.members;
    let changed = members.set_member_role(&session.caller, &id, &user, body.role);
    reply(changed.await?)
}

async fn remove_member(session: Session, Path((id, user)): Path<(WorkspaceId, UserId)>) -> Done {
    let members = &session.cases.members;
    members.remove_member(&session.caller, &id, &user).await?;
    done()
}

#[derive(Deserialize)]
struct ChatRequest {
    instruction: String,
    history: Option<Vec<Turn>>,
}

response!(SourceResponse from ChatSource {
    id: DocumentId,
    title: String,
});

#[derive(Serialize)]
struct ChatResponse {
    answer: String,
    /// The documents that the answer draws on.
    sources: Vec<SourceResponse>,
}

async fn chat(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<ChatRequest>,
) -> Reply<ChatResponse> {
    let history = chat_turns(body.history);
    let chat = &session.cases.workspace_chat;
    let answer = chat.ask(&session.caller, &id, &body.instruction, &history);
    let answer = answer.await?;
    Ok(Json(ChatResponse {
        answer: answer.text,
        sources: answer.sources.into_iter().map(Into::into).collect(),
    }))
}
