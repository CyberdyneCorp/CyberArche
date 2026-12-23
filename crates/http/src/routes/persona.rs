//! A workspace's instructions for the assistant and what it remembers
//! (ai-agent spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Created, Done, Params, Reply, Session, created, done, list, reply};
use axum::extract::Path;
use axum::routing::{get, patch};
use axum::{Json, Router};
use cyberarche_application::use_cases::agent_persona::InstructionScope;
use cyberarche_domain::agent_persona::AgentMemory;
use cyberarche_domain::ids::{AgentMemoryId, UserId, WorkspaceId};
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let instructions = get(instructions)
        .put(set_instructions)
        .delete(clear_instructions);
    let memory = patch(update_memory).delete(delete_memory);
    let routes = Router::new()
        .route("/instructions", instructions)
        .route("/memories", get(list_memories).post(add_memory))
        .route("/memories/{memory_id}", memory);
    Router::new().nest("/api/v1/workspaces/{workspace_id}/agent", routes)
}

/// Everything but "personal" means the shared instructions.
fn scope_of(name: &str) -> InstructionScope {
    match name {
        "personal" => InstructionScope::Personal,
        _ => InstructionScope::Workspace,
    }
}

#[derive(Serialize)]
struct InstructionsResponse {
    workspace: Option<String>,
    personal: Option<String>,
}

async fn instructions(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<InstructionsResponse> {
    let read = |scope| {
        let persona = &session.cases.persona;
        persona.instructions(&session.caller, &id, scope)
    };
    Ok(Json(InstructionsResponse {
        workspace: read(InstructionScope::Workspace).await?,
        personal: read(InstructionScope::Personal).await?,
    }))
}

#[derive(Deserialize)]
struct SetInstructionsRequest {
    scope: String,
    text: String,
}

async fn set_instructions(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<SetInstructionsRequest>,
) -> Done {
    let persona = &session.cases.persona;
    let scope = scope_of(&body.scope);
    persona
        .set_instructions(&session.caller, &id, scope, &body.text)
        .await?;
    done()
}

#[derive(Deserialize)]
struct ScopeQuery {
    #[serde(default)]
    scope: String,
}

async fn clear_instructions(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Params(query): Params<ScopeQuery>,
) -> Done {
    let persona = &session.cases.persona;
    let scope = scope_of(&query.scope);
    persona
        .clear_instructions(&session.caller, &id, scope)
        .await?;
    done()
}

response!(MemoryResponse from AgentMemory {
    id: AgentMemoryId,
    text: String,
    created_by: UserId,
    created_at: Time,
    updated_at: Time,
});

#[derive(Deserialize)]
struct MemoryRequest {
    text: String,
}

async fn list_memories(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<MemoryResponse>> {
    let persona = &session.cases.persona;
    list(persona.list_memories(&session.caller, &id).await?)
}

async fn add_memory(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<MemoryRequest>,
) -> Created<MemoryResponse> {
    let persona = &session.cases.persona;
    created(persona.add_memory(&session.caller, &id, &body.text).await?)
}

async fn update_memory(
    session: Session,
    Path((id, memory)): Path<(WorkspaceId, AgentMemoryId)>,
    Body(body): Body<MemoryRequest>,
) -> Reply<MemoryResponse> {
    let persona = &session.cases.persona;
    let updated = persona.update_memory(&session.caller, &id, &memory, &body.text);
    reply(updated.await?)
}

async fn delete_memory(
    session: Session,
    Path((id, memory)): Path<(WorkspaceId, AgentMemoryId)>,
) -> Done {
    let persona = &session.cases.persona;
    persona.delete_memory(&session.caller, &id, &memory).await?;
    done()
}
