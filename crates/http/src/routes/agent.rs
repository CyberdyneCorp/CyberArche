//! The assistant of a document (ai-agent spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{
    AccessToken, Body, Created, Done, Reply, Session, Upload, created, done, list, reply,
};
use crate::lax;
use axum::extract::Path;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use cyberarche_application::ports::agent::AgentRun;
use cyberarche_application::use_cases::agent::{
    AgentAnswer, ChatTurn, Question, SessionOptions, ToolCallLog, ToolKind,
};
use cyberarche_domain::ids::{AgentRunId, ConnectorId, DocumentId, UserId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const BASE: &str = "/api/v1/documents/{document_id}/agent";

pub fn routes() -> Router<ApiState> {
    let routes = Router::new()
        .route("/ask", post(ask))
        .route("/summarize", post(summarize))
        .route("/draft", post(draft))
        .route("/transform", post(transform))
        .route("/continue", post(continue_writing))
        .route("/blocks", post(insert_blocks))
        .route(
            "/blocks/{block_id}",
            patch(replace_text).delete(delete_block),
        )
        .route("/ingest", post(ingest))
        .route("/runs", get(run_history));
    Router::new().nest(BASE, routes)
}

#[derive(Deserialize)]
pub struct Turn {
    role: String,
    content: String,
}

pub fn chat_turns(turns: Option<Vec<Turn>>) -> Vec<ChatTurn> {
    let turns = turns.unwrap_or_default().into_iter();
    let convert = |Turn { role, content }| ChatTurn { role, content };
    turns.map(convert).collect()
}

#[derive(Deserialize)]
struct AskRequest {
    instruction: String,
    /// The external connectors to use. All enabled ones if left out.
    enabled_connectors: Option<Vec<ConnectorId>>,
    history: Option<Vec<Turn>>,
    #[serde(default, deserialize_with = "lax::flag")]
    reasoning: bool,
}

#[derive(Serialize)]
struct ToolCallResponse {
    name: String,
    /// "mcp", "editing" or "builtin".
    kind: &'static str,
    connector: Option<String>,
    arguments: Map<String, Value>,
    result: String,
    ok: bool,
}

impl From<ToolCallLog> for ToolCallResponse {
    fn from(call: ToolCallLog) -> Self {
        let (kind, connector) = match call.kind {
            ToolKind::Editing => ("editing", None),
            ToolKind::Mcp(slug) => ("mcp", Some(slug)),
            ToolKind::Builtin => ("builtin", None),
        };
        Self {
            name: call.name,
            kind,
            connector,
            arguments: call.arguments,
            result: call.result,
            ok: call.ok,
        }
    }
}

#[derive(Serialize)]
struct AskResponse {
    answer: String,
    /// The answer in a form that can be inserted into the document.
    blocks: Vec<Value>,
    tool_calls: Vec<ToolCallResponse>,
}

impl From<AgentAnswer> for AskResponse {
    fn from(answer: AgentAnswer) -> Self {
        Self {
            answer: answer.text,
            blocks: answer.blocks,
            tool_calls: answer.tool_calls.into_iter().map(Into::into).collect(),
        }
    }
}

async fn ask(
    session: Session,
    AccessToken(token): AccessToken,
    Path(id): Path<DocumentId>,
    Body(body): Body<AskRequest>,
) -> Reply<AskResponse> {
    let connectors = body.enabled_connectors;
    let question = Question {
        instruction: body.instruction,
        history: chat_turns(body.history),
        reasoning: body.reasoning,
        options: SessionOptions {
            connectors: connectors.map(HashSet::from_iter),
            access_token: Some(token),
        },
    };
    let agent = &session.cases.agent;
    reply(agent.ask(&session.caller, &id, &question).await?)
}

#[derive(Serialize)]
struct BlocksResponse {
    blocks: Vec<Value>,
    /// Whether they are already in the document.
    inserted: bool,
}

#[derive(Deserialize)]
struct SummarizeRequest {
    /// The whole document if left out.
    block_ids: Option<Vec<String>>,
}

async fn summarize(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<Option<SummarizeRequest>>,
) -> Reply<BlocksResponse> {
    let selected = body.and_then(|body| body.block_ids).unwrap_or_default();
    let agent = &session.cases.agent;
    let blocks = agent.summarize(&session.caller, &id, &selected).await?;
    Ok(Json(BlocksResponse {
        blocks,
        inserted: false,
    }))
}

async fn draft(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<AskRequest>,
) -> Reply<BlocksResponse> {
    let agent = &session.cases.agent;
    let blocks = agent.draft(&session.caller, &id, &body.instruction).await?;
    Ok(Json(BlocksResponse {
        blocks,
        inserted: false,
    }))
}

#[derive(Deserialize)]
struct InsertBlocksRequest {
    blocks: Vec<Map<String, Value>>,
}

async fn insert_blocks(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<InsertBlocksRequest>,
) -> Created<BlocksResponse> {
    let blocks: Vec<Value> = body.blocks.into_iter().map(Value::Object).collect();
    let agent = &session.cases.agent;
    agent.apply_blocks(&session.caller, &id, &blocks).await?;
    created(BlocksResponse {
        blocks,
        inserted: true,
    })
}

#[derive(Serialize, Deserialize)]
struct Text {
    text: String,
}

async fn replace_text(
    session: Session,
    Path((id, block)): Path<(DocumentId, String)>,
    Body(body): Body<Text>,
) -> Reply<Value> {
    let data = json!({"text": body.text});
    let agent = &session.cases.agent;
    agent
        .update_block(&session.caller, &id, &block, &data)
        .await?;
    Ok(Json(json!({"block_id": block})))
}

async fn delete_block(session: Session, Path((id, block)): Path<(DocumentId, String)>) -> Done {
    let agent = &session.cases.agent;
    agent.delete_block(&session.caller, &id, &block).await?;
    done()
}

#[derive(Deserialize)]
struct TransformRequest {
    text: String,
    action: String,
    /// What to change it to, such as a language.
    target: Option<String>,
}

async fn transform(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<TransformRequest>,
) -> Reply<Text> {
    let agent = &session.cases.agent;
    let target = body.target.as_deref();
    let text = agent
        .transform_text(&session.caller, &id, &body.text, &body.action, target)
        .await?;
    Ok(Json(Text { text }))
}

#[derive(Deserialize)]
struct ContinueRequest {
    preceding_text: String,
}

async fn continue_writing(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<ContinueRequest>,
) -> Reply<Text> {
    let agent = &session.cases.agent;
    let text = agent
        .continue_writing(&session.caller, &id, &body.preceding_text)
        .await?;
    Ok(Json(Text { text }))
}

async fn ingest(
    session: Session,
    Path(id): Path<DocumentId>,
    Upload(file): Upload,
) -> Created<BlocksResponse> {
    let agent = &session.cases.agent;
    let blocks = agent.ingest_file(&session.caller, &id, file).await?;
    let inserted = !blocks.is_empty();
    created(BlocksResponse { blocks, inserted })
}

response!(AgentRunResponse from AgentRun {
    id: AgentRunId,
    user_id: UserId,
    model: String,
    prompt: String,
    tools_used: Vec<String>,
    outcome: Option<String>,
    started_at: Time,
});

async fn run_history(session: Session, Path(id): Path<DocumentId>) -> Reply<Vec<AgentRunResponse>> {
    list(
        session
            .cases
            .agent
            .run_history(&session.caller, &id)
            .await?,
    )
}
