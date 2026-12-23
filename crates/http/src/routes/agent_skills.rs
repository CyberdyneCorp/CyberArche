//! Saved instructions with variables (ai-agent spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list, reply};
use axum::extract::Path;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use cyberarche_application::use_cases::skills::SkillText;
use cyberarche_domain::ids::{AgentSkillId, UserId, WorkspaceId};
use cyberarche_domain::skills::AgentSkill;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/agent/skills";
    let one = format!("{base}/{{skill_id}}");
    Router::new()
        .route(base, get(list_skills).post(save))
        .route(&one, put(update).delete(delete))
        .route(&format!("{one}/instantiate"), post(instantiate))
}

response!(SkillResponse from AgentSkill {
    id: AgentSkillId,
    name: String,
    description: String,
    instruction: String,
    variables: Vec<String>,
    created_by: UserId,
    created_at: Time,
});

#[derive(Deserialize)]
struct SaveSkillRequest {
    name: String,
    instruction: String,
    #[serde(default)]
    description: String,
}

impl From<SaveSkillRequest> for SkillText {
    fn from(request: SaveSkillRequest) -> Self {
        Self {
            name: request.name,
            instruction: request.instruction,
            description: request.description,
        }
    }
}

async fn list_skills(session: Session, Path(id): Path<WorkspaceId>) -> Reply<Vec<SkillResponse>> {
    list(session.cases.skills.list(&session.caller, &id).await?)
}

async fn save(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<SaveSkillRequest>,
) -> Created<SkillResponse> {
    let skills = &session.cases.skills;
    created(skills.save(&session.caller, &id, &body.into()).await?)
}

async fn update(
    session: Session,
    Path((id, skill)): Path<(WorkspaceId, AgentSkillId)>,
    Body(body): Body<SaveSkillRequest>,
) -> Reply<SkillResponse> {
    let skills = &session.cases.skills;
    let text = body.into();
    reply(skills.update(&session.caller, &id, &skill, &text).await?)
}

async fn delete(session: Session, Path((id, skill)): Path<(WorkspaceId, AgentSkillId)>) -> Done {
    let skills = &session.cases.skills;
    skills.delete(&session.caller, &id, &skill).await?;
    done()
}

#[derive(Deserialize)]
struct InstantiateRequest {
    #[serde(default)]
    values: HashMap<String, String>,
}

#[derive(Serialize)]
struct InstructionResponse {
    instruction: String,
}

async fn instantiate(
    session: Session,
    Path((id, skill)): Path<(WorkspaceId, AgentSkillId)>,
    Body(body): Body<InstantiateRequest>,
) -> Reply<InstructionResponse> {
    let skills = &session.cases.skills;
    let instruction = skills
        .instantiate(&session.caller, &id, &skill, &body.values)
        .await?;
    Ok(Json(InstructionResponse { instruction }))
}
