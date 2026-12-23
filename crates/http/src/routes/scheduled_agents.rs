//! Tasks that the assistant does on its own (autonomous-agents spec).

use crate::ApiState;
use crate::dto::{OptionalTime, Time, response};
use crate::extract::{
    Body, Created, Done, Reply, Session, created, done, list, optional_id, reply,
};
use crate::lax;
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, patch};
use cyberarche_application::use_cases::scheduled_agents::NewScheduledTask;
use cyberarche_domain::ids::{
    AgentTaskRunId, DocumentId, ScheduledAgentTaskId, UserId, WorkspaceId,
};
use cyberarche_domain::scheduled_agents::{AgentTaskRun, ScheduledAgentTask};
use serde::Deserialize;

type TaskPath = Path<(WorkspaceId, ScheduledAgentTaskId)>;

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/agent/tasks";
    let one = format!("{base}/{{task_id}}");
    Router::new()
        .route(base, get(list_tasks).post(create))
        .route(&one, patch(set_enabled).delete(delete))
        .route(&format!("{one}/runs"), get(runs))
}

response!(TaskResponse from ScheduledAgentTask {
    id: ScheduledAgentTaskId,
    name: String,
    instruction: String,
    schedule_cron: String,
    document_id: Option<DocumentId>,
    enabled: bool,
    next_run_at: OptionalTime,
    owner_id: UserId,
    max_tool_rounds: i32,
    max_wall_seconds: i32,
    max_actions: i32,
});

response!(RunResponse from AgentTaskRun {
    id: AgentTaskRunId,
    trigger: String,
    outcome: String,
    document_id: Option<DocumentId>,
    detail: String,
    started_at: Time,
    finished_at: OptionalTime,
});

#[derive(Deserialize)]
struct CreateRequest {
    name: String,
    instruction: String,
    schedule_cron: String,
    document_id: Option<String>,
    #[serde(default = "tool_rounds", deserialize_with = "lax::int")]
    max_tool_rounds: i32,
    #[serde(default = "wall_seconds", deserialize_with = "lax::int")]
    max_wall_seconds: i32,
    #[serde(default = "actions", deserialize_with = "lax::int")]
    max_actions: i32,
}

fn tool_rounds() -> i32 {
    8
}

fn wall_seconds() -> i32 {
    120
}

fn actions() -> i32 {
    20
}

async fn list_tasks(session: Session, Path(id): Path<WorkspaceId>) -> Reply<Vec<TaskResponse>> {
    list(
        session
            .cases
            .scheduled_agents
            .list(&session.caller, &id)
            .await?,
    )
}

async fn create(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<CreateRequest>,
) -> Created<TaskResponse> {
    let new = NewScheduledTask {
        name: body.name,
        instruction: body.instruction,
        schedule_cron: body.schedule_cron,
        document_id: optional_id(body.document_id),
        max_tool_rounds: body.max_tool_rounds,
        max_wall_seconds: body.max_wall_seconds,
        max_actions: body.max_actions,
    };
    let tasks = &session.cases.scheduled_agents;
    created(tasks.create(&session.caller, &id, new).await?)
}

#[derive(Deserialize)]
struct EnabledRequest {
    #[serde(deserialize_with = "lax::flag")]
    enabled: bool,
}

async fn set_enabled(
    session: Session,
    Path((id, task)): TaskPath,
    Body(body): Body<EnabledRequest>,
) -> Reply<TaskResponse> {
    let tasks = &session.cases.scheduled_agents;
    let changed = tasks.set_enabled(&session.caller, &id, &task, body.enabled);
    reply(changed.await?)
}

async fn delete(session: Session, Path((id, task)): TaskPath) -> Done {
    let tasks = &session.cases.scheduled_agents;
    tasks.delete(&session.caller, &id, &task).await?;
    done()
}

async fn runs(session: Session, Path((id, task)): TaskPath) -> Reply<Vec<RunResponse>> {
    let tasks = &session.cases.scheduled_agents;
    list(tasks.list_runs(&session.caller, &id, &task).await?)
}
