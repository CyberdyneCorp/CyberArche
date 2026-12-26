//! The tools. `tools.json` describes them to clients.

use crate::McpServer;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::rag::RagQueryMode;
use cyberarche_application::ports::web_media::WebMedia;
use cyberarche_application::use_cases::documents::CreateDocument;
use cyberarche_application::use_cases::knowledge::SourceFile;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::ids::{DocumentId, TeamspaceId, WorkspaceId};
use rmcp::model::Tool;
use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

static TOOLS: LazyLock<Vec<Tool>> =
    LazyLock::new(|| serde_json::from_str(include_str!("tools.json")).expect("valid tools"));

/// Those that change something.
const CHANGES: [&str; 4] = [
    "create_document",
    "insert_blocks",
    "replace_block",
    "ingest_file",
];

const WEB_TOOLS: [&str; 2] = ["web_search", "youtube_transcript"];

pub enum Output {
    Object(Value),
    List(Vec<Value>),
}

fn arguments<T: DeserializeOwned>(arguments: Value) -> AppResult<T> {
    let read = serde_json::from_value(arguments);
    read.map_err(|error| AppError::validation(&format!("invalid arguments: {error}")))
}

/// Models sometimes send numbers as text.
fn count<'de, D: Deserializer<'de>>(input: D) -> Result<usize, D::Error> {
    let value = Value::deserialize(input)?;
    let count = match &value {
        Value::String(text) => text.trim().parse().ok(),
        value => value.as_u64().and_then(|count| count.try_into().ok()),
    };
    count.ok_or_else(|| D::Error::custom(format!("{value} is not a valid count")))
}

fn optional_id<T: From<String>>(id: Option<String>) -> Option<T> {
    id.filter(|id| !id.is_empty()).map(T::from)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InWorkspace {
    workspace_id: WorkspaceId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchDocuments {
    query: String,
    #[serde(default = "twenty", deserialize_with = "count")]
    limit: usize,
}

fn twenty() -> usize {
    20
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadDocument {
    document_id: DocumentId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewDocument {
    workspace_id: WorkspaceId,
    title: String,
    parent_id: Option<String>,
    teamspace_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InsertBlocks {
    document_id: DocumentId,
    blocks: Vec<Map<String, Value>>,
    after_block_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaceBlock {
    document_id: DocumentId,
    block_id: String,
    block: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RagQuery {
    workspace_id: WorkspaceId,
    query: String,
    #[serde(default = "hybrid")]
    mode: String,
}

fn hybrid() -> String {
    RagQueryMode::Hybrid.as_str().to_owned()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IngestFile {
    workspace_id: WorkspaceId,
    filename: String,
    content_base64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebSearch {
    query: String,
    #[serde(default = "ten", deserialize_with = "count")]
    num: usize,
}

fn ten() -> usize {
    10
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct YoutubeTranscript {
    video: String,
    lang: Option<String>,
}

pub(crate) fn is_changing(tool: &str) -> bool {
    CHANGES.contains(&tool)
}

impl McpServer {
    pub(crate) fn offers(&self, name: &str) -> bool {
        let known = TOOLS.iter().any(|tool| tool.name == name);
        known && (self.web_media.is_some() || !WEB_TOOLS.contains(&name))
    }

    pub(crate) fn offered_tools(&self) -> Vec<Tool> {
        let offered = TOOLS.iter().filter(|tool| self.offers(&tool.name));
        offered.cloned().collect()
    }

    pub(crate) async fn call(
        &self,
        caller: &CallerContext,
        token: &str,
        name: &str,
        input: Value,
    ) -> AppResult<Output> {
        match name {
            "list_workspaces" => self.list_workspaces(caller, arguments(input)?).await,
            "list_teamspaces" => self.list_teamspaces(caller, arguments(input)?).await,
            "search_documents" => self.search_documents(caller, arguments(input)?).await,
            "read_document" => self.read_document(caller, arguments(input)?).await,
            "create_document" => self.create_document(caller, arguments(input)?).await,
            "insert_blocks" => self.insert_blocks(caller, arguments(input)?).await,
            "replace_block" => self.replace_block(caller, arguments(input)?).await,
            "rag_query" => self.rag_query(caller, arguments(input)?).await,
            "ingest_file" => self.ingest_file(caller, arguments(input)?).await,
            "web_search" => self.web_search(token, arguments(input)?).await,
            "youtube_transcript" => self.youtube_transcript(token, arguments(input)?).await,
            _ => Err(AppError::not_found("no such tool")),
        }
    }

    async fn list_workspaces(&self, caller: &CallerContext, _: NoArguments) -> AppResult<Output> {
        let workspaces = self.cases.workspaces.list(caller).await?.into_iter();
        let workspaces =
            workspaces.map(|workspace| json!({"id": workspace.id, "name": workspace.name}));
        Ok(Output::List(workspaces.collect()))
    }

    async fn list_teamspaces(
        &self,
        caller: &CallerContext,
        input: InWorkspace,
    ) -> AppResult<Output> {
        let teamspaces = self.cases.teamspaces.list(caller, &input.workspace_id);
        let teamspaces = teamspaces.await?.into_iter();
        let teamspaces =
            teamspaces.map(|teamspace| json!({"id": teamspace.id, "name": teamspace.name}));
        Ok(Output::List(teamspaces.collect()))
    }

    async fn search_documents(
        &self,
        caller: &CallerContext,
        input: SearchDocuments,
    ) -> AppResult<Output> {
        let documents = &self.cases.documents;
        let found = documents.search(caller, &input.query, input.limit).await?;
        let found = found.into_iter().map(|document| {
            json!({
                "id": document.id,
                "title": document.title,
                "workspace_id": document.workspace_id,
            })
        });
        Ok(Output::List(found.collect()))
    }

    async fn read_document(
        &self,
        caller: &CallerContext,
        input: ReadDocument,
    ) -> AppResult<Output> {
        let document = self.cases.documents.get(caller, &input.document_id).await?;
        let blocks = self
            .cases
            .realtime
            .read_blocks(caller, &document.id)
            .await?;
        Ok(Output::Object(json!({
            "id": document.id,
            "title": document.title,
            "workspace_id": document.workspace_id,
            "blocks": blocks,
        })))
    }

    async fn create_document(
        &self,
        caller: &CallerContext,
        input: NewDocument,
    ) -> AppResult<Output> {
        let new = CreateDocument {
            workspace_id: input.workspace_id,
            title: input.title,
            parent_id: optional_id::<DocumentId>(input.parent_id),
            teamspace_id: optional_id::<TeamspaceId>(input.teamspace_id),
            folder_id: None,
        };
        let document = self.cases.documents.create(caller, new).await?;
        Ok(Output::Object(
            json!({"id": document.id, "title": document.title}),
        ))
    }

    async fn insert_blocks(
        &self,
        caller: &CallerContext,
        input: InsertBlocks,
    ) -> AppResult<Output> {
        let blocks: Vec<Value> = input.blocks.into_iter().map(Value::Object).collect();
        let after = input.after_block_id.as_deref();
        let agent = &self.cases.agent;
        agent
            .insert_blocks(caller, &input.document_id, &blocks, after)
            .await?;
        Ok(Output::Object(json!({"inserted": blocks.len()})))
    }

    async fn replace_block(
        &self,
        caller: &CallerContext,
        input: ReplaceBlock,
    ) -> AppResult<Output> {
        let block = Value::Object(input.block);
        let agent = &self.cases.agent;
        agent
            .replace_block(caller, &input.document_id, &input.block_id, &block)
            .await?;
        Ok(Output::Object(json!({"replaced": input.block_id})))
    }

    async fn rag_query(&self, caller: &CallerContext, input: RagQuery) -> AppResult<Output> {
        let mode = input.mode.parse()?;
        let knowledge = &self.cases.knowledge;
        let result = knowledge
            .query(caller, &input.workspace_id, &input.query, mode)
            .await?;
        Ok(Output::Object(
            json!({"result": result, "mode": mode.as_str()}),
        ))
    }

    async fn ingest_file(&self, caller: &CallerContext, input: IngestFile) -> AppResult<Output> {
        // Models wrap long lines.
        let in_alphabet = |c: &char| c.is_ascii_alphanumeric() || "+/=".contains(*c);
        let content: String = input.content_base64.chars().filter(in_alphabet).collect();
        let content = BASE64_STANDARD.decode(content);
        let file = SourceFile {
            filename: input.filename,
            content: content
                .map_err(|_| AppError::validation("content_base64 is not valid base64"))?,
            content_type: "application/octet-stream".to_owned(),
        };
        let knowledge = &self.cases.knowledge;
        let record = knowledge
            .ingest_file(caller, &input.workspace_id, file, false)
            .await?;
        Ok(Output::Object(
            json!({"task_id": record.task_id, "status": record.status.as_str()}),
        ))
    }

    fn web(&self) -> AppResult<&dyn WebMedia> {
        let web = self.web_media.as_deref();
        web.ok_or_else(|| AppError::not_found("web search is not configured"))
    }

    async fn web_search(&self, token: &str, input: WebSearch) -> AppResult<Output> {
        let results = self.web()?.search(token, &input.query, input.num).await?;
        let results = results.into_iter().map(
            |result| json!({"title": result.title, "url": result.url, "snippet": result.snippet}),
        );
        Ok(Output::List(results.collect()))
    }

    async fn youtube_transcript(&self, token: &str, input: YoutubeTranscript) -> AppResult<Output> {
        let web = self.web()?;
        let transcript = web.youtube_transcript(token, &input.video, input.lang.as_deref());
        let transcript = transcript.await?;
        Ok(Output::Object(json!({
            "video_id": transcript.video_id,
            "title": transcript.title,
            "lang": transcript.lang,
            "text": transcript.text,
        })))
    }
}
