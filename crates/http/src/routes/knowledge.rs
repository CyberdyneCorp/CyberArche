//! The knowledge base of a workspace (rag-knowledge spec).

use crate::ApiState;
use crate::dto::Time;
use crate::extract::{Body, Done, Reply, Session, Upload, done, list, reply};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use cyberarche_application::AppError;
use cyberarche_application::ports::rag::{IngestionRecord, RagQueryMode, RagTask};
use cyberarche_domain::ids::WorkspaceId;
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};
use subtle::ConstantTimeEq;

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/knowledge";
    Router::new()
        .route(&format!("{base}/files"), get(list_sources).post(ingest))
        .route(&format!("{base}/files/async"), post(enqueue))
        .route(&format!("{base}/files/{{filename}}"), delete(remove))
        .route(&format!("{base}/tasks/{{task_id}}"), get(task_status))
        .route(&format!("{base}/query"), post(query))
        .route("/api/v1/webhooks/rag/{task_id}", post(task_completed))
}

#[derive(Serialize)]
struct IngestionResponse {
    task_id: String,
    filename: String,
    status: &'static str,
    error: Option<String>,
    created_at: Time,
}

impl From<IngestionRecord> for IngestionResponse {
    fn from(record: IngestionRecord) -> Self {
        Self {
            task_id: record.task_id,
            filename: record.filename,
            status: record.status.as_str(),
            error: record.error,
            created_at: record.created_at.into(),
        }
    }
}

async fn ingest(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Upload(file): Upload,
) -> Result<(StatusCode, Json<IngestionResponse>), crate::error::ApiError> {
    let knowledge = &session.cases.knowledge;
    let record = knowledge.ingest_file(&session.caller, &id, file, false);
    Ok((StatusCode::ACCEPTED, Json(record.await?.into())))
}

#[derive(Serialize)]
struct QueuedResponse {
    job_id: String,
    status: &'static str,
}

/// Answers at once; a worker sends the file to the RAG service.
async fn enqueue(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Upload(file): Upload,
) -> Result<(StatusCode, Json<QueuedResponse>), crate::error::ApiError> {
    let knowledge = &session.cases.knowledge;
    let job_id = knowledge.enqueue_ingestion(&session.caller, &id, file, false);
    let queued = QueuedResponse {
        job_id: job_id.await?,
        status: "queued",
    };
    Ok((StatusCode::ACCEPTED, Json(queued)))
}

async fn list_sources(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<IngestionResponse>> {
    let knowledge = &session.cases.knowledge;
    list(knowledge.list_sources(&session.caller, &id).await?)
}

async fn task_status(
    session: Session,
    Path((id, task)): Path<(WorkspaceId, String)>,
) -> Reply<IngestionResponse> {
    let knowledge = &session.cases.knowledge;
    reply(knowledge.refresh_task(&session.caller, &id, &task).await?)
}

#[derive(Deserialize)]
struct QueryRequest {
    query: String,
    #[serde(default = "hybrid", deserialize_with = "query_mode")]
    mode: RagQueryMode,
}

fn hybrid() -> RagQueryMode {
    RagQueryMode::Hybrid
}

fn query_mode<'de, D: Deserializer<'de>>(input: D) -> Result<RagQueryMode, D::Error> {
    let name = String::deserialize(input)?;
    let expected = "expected 'local', 'global', 'hybrid', 'naive' or 'mix'";
    name.parse().map_err(|_| D::Error::custom(expected))
}

#[derive(Serialize)]
struct QueryResponse {
    result: String,
    mode: &'static str,
}

async fn query(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<QueryRequest>,
) -> Reply<QueryResponse> {
    let knowledge = &session.cases.knowledge;
    let result = knowledge.query(&session.caller, &id, &body.query, body.mode);
    Ok(Json(QueryResponse {
        result: result.await?,
        mode: body.mode.as_str(),
    }))
}

async fn remove(session: Session, Path((id, filename)): Path<(WorkspaceId, String)>) -> Done {
    let knowledge = &session.cases.knowledge;
    knowledge
        .delete_source(&session.caller, &id, &filename)
        .await?;
    done()
}

#[derive(Deserialize)]
struct WebhookPayload {
    status: String,
    error_message: Option<String>,
}

/// The RAG service calls this. A shared secret takes the place of a user.
async fn task_completed(
    State(state): State<ApiState>,
    Path(task_id): Path<String>,
    headers: HeaderMap,
    Body(payload): Body<WebhookPayload>,
) -> Done {
    let secret = state.settings.rag_webhook_secret.as_bytes();
    let provided = headers.get("x-webhook-secret");
    let provided = provided.map(|value| value.as_bytes()).unwrap_or_default();
    if secret.is_empty() || !bool::from(provided.ct_eq(secret)) {
        return Err(AppError::not_authenticated("bad webhook secret").into());
    }
    let task = RagTask {
        task_id,
        status: payload.status.parse()?,
        error: payload.error_message,
    };
    state.cases.knowledge.complete_from_webhook(task).await?;
    done()
}
