//! The document agent (ai-agent spec).
//!
//! It answers from the open document and the workspace's knowledge, and edits
//! through the same CRDT channel as people do, as "agent:<user>". It acts with
//! the caller's permissions, and every run is recorded.

mod blocks;
mod prompts;
pub mod render;
mod run;
mod tool_specs;
mod tools;

pub use blocks::{answer_blocks, expand_block, normalize_block, render_block};
pub use prompts::ChatTurn;
pub(super) use prompts::history_messages;
pub use run::{BackgroundLimits, BackgroundResult, RunOutcome, ToolCallLog};
pub use tool_specs::{ToolKind, classify_tool};

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::agent::{AgentRun, AgentRunRepository};
use crate::ports::code_exec::CodeExecution;
use crate::ports::crdt::CrdtEngine;
use crate::ports::extraction::FileExtractor;
use crate::ports::images::ImageGeneration;
use crate::ports::llm::{Llm, LlmMessage};
use crate::ports::meetings::Meetings;
use crate::ports::repositories::DocumentRepository;
use crate::ports::storage::{Blob, BlobStorage};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::ports::web_media::WebMedia;
use crate::use_cases::agent_persona::AgentPersonaUseCases;
use crate::use_cases::connectors::{ConnectorSession, ConnectorUseCases};
use crate::use_cases::google_workspace::GoogleWorkspaceUseCases;
use crate::use_cases::knowledge::{KnowledgeUseCases, SourceFile};
use crate::use_cases::realtime::RealtimeUseCases;
use cyberarche_domain::blocks::validate_block_type;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{ConnectorId, DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use run::RunLimits;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

const MAX_HISTORY_TURNS: usize = 10;

/// What a run may see and do.
#[derive(Clone, Copy)]
pub struct Session<'a> {
    pub caller: &'a CallerContext,
    pub workspace: &'a WorkspaceId,
    /// The open document.
    pub document: &'a DocumentId,
    pub options: &'a SessionOptions,
    /// Nobody is watching, so destructive tools are off.
    pub background: bool,
}

#[derive(Clone, Default)]
pub struct SessionOptions {
    /// The external connectors to use; `None` allows all.
    pub connectors: Option<HashSet<ConnectorId>>,
    /// The caller's own token, for services that check access themselves. It is
    /// only passed on, never logged or stored.
    pub access_token: Option<String>,
}

impl Session<'_> {
    fn access_token(&self) -> Option<&str> {
        let token = self.options.access_token.as_deref();
        token.filter(|token| !token.is_empty())
    }

    fn connector_scope(&self) -> ConnectorSession<'_> {
        ConnectorSession {
            document: Some(self.document),
            allowed: self.options.connectors.as_ref(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Question {
    pub instruction: String,
    /// Earlier turns, so that "insert the plot" can be understood.
    pub history: Vec<ChatTurn>,
    /// Think longer.
    pub reasoning: bool,
    pub options: SessionOptions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentAnswer {
    pub text: String,
    /// The answer as blocks to insert. Empty when the agent has already edited
    /// the document, so that the content is not added twice.
    pub blocks: Vec<Value>,
    pub tool_calls: Vec<ToolCallLog>,
}

/// Tools of optional services that are `None` are not offered.
#[derive(Clone)]
pub struct AgentUseCases {
    pub llm: Arc<dyn Llm>,
    pub documents: Arc<dyn DocumentRepository>,
    pub realtime: Arc<RealtimeUseCases>,
    pub knowledge: Arc<KnowledgeUseCases>,
    pub runs: Arc<dyn AgentRunRepository>,
    pub extractor: Arc<dyn FileExtractor>,
    pub engine: Arc<dyn CrdtEngine>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub blobs: Arc<dyn BlobStorage>,
    /// Recorded for runs whose response does not name a model.
    pub model_name: String,
    pub connectors: Option<Arc<ConnectorUseCases>>,
    pub images: Option<Arc<dyn ImageGeneration>>,
    pub code: Option<Arc<dyn CodeExecution>>,
    pub meetings: Option<Arc<dyn Meetings>>,
    pub web_media: Option<Arc<dyn WebMedia>>,
    pub persona: Option<Arc<AgentPersonaUseCases>>,
    pub google: Option<Arc<GoogleWorkspaceUseCases>>,
}

/// An image block for a stored file.
fn build_file_block(ids: &dyn IdGenerator, url: &str, alt: &str) -> Value {
    json!({"id": ids.new_id(), "type": "image", "data": {"url": url, "alt": alt}})
}

impl AgentUseCases {
    /// Answers or acts on the open document, using tools.
    pub async fn ask(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        question: &Question,
    ) -> AppResult<AgentAnswer> {
        let instruction = &question.instruction;
        let (document, mut messages) = self.open(caller, id, instruction).await?;
        let history = history_messages(&question.history, MAX_HISTORY_TURNS);
        messages.splice(1..1, history);
        let session = Session {
            caller,
            workspace: &document.workspace_id,
            document: id,
            options: &question.options,
            background: false,
        };
        let effort = if question.reasoning {
            "medium"
        } else {
            "minimal"
        };
        let run = self
            .run(
                &session,
                instruction,
                messages,
                effort,
                &RunLimits::default(),
            )
            .await?;
        let blocks = if run.edited() {
            Vec::new()
        } else {
            answer_blocks(self.ids.as_ref(), &run.text)
        };
        Ok(AgentAnswer {
            text: run.text,
            blocks,
            tool_calls: run.tool_calls,
        })
    }

    /// Runs without anyone watching, within limits and without destructive tools.
    pub async fn run_background(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        instruction: &str,
        limits: BackgroundLimits,
    ) -> AppResult<BackgroundResult> {
        let (document, messages) = self.open(caller, id, instruction).await?;
        let session = Session {
            caller,
            workspace: &document.workspace_id,
            document: id,
            options: &SessionOptions::default(),
            background: true,
        };
        let limits = limits.starting_at(self.clock.now());
        let run = self
            .run(&session, instruction, messages, "minimal", &limits)
            .await?;
        Ok(BackgroundResult {
            edited: run.edited(),
            text: run.text,
            outcome: run.outcome,
            tools_used: run.tool_calls.into_iter().map(|call| call.name).collect(),
            workspace_id: document.workspace_id,
        })
    }

    /// Summarizes the given blocks, or the whole document when there are none.
    pub async fn summarize(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        blocks: &[String],
    ) -> AppResult<Vec<Value>> {
        let instruction = prompts::summarize(blocks);
        self.ask_for_blocks(caller, id, instruction).await
    }

    pub async fn draft(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        instruction: &str,
    ) -> AppResult<Vec<Value>> {
        let instruction = format!("Draft the following as document content:\n{instruction}");
        self.ask_for_blocks(caller, id, instruction).await
    }

    async fn ask_for_blocks(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        instruction: String,
    ) -> AppResult<Vec<Value>> {
        let question = Question {
            instruction,
            ..Question::default()
        };
        Ok(self.ask(caller, id, &question).await?.blocks)
    }

    /// Changes a selected text (inline-ai-selection spec). It only returns the
    /// new text; the editor applies it. Viewers may use it.
    pub async fn transform_text(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        text: &str,
        action: &str,
        target: Option<&str>,
    ) -> AppResult<String> {
        self.require_document(caller, id, Role::Viewer).await?;
        let prompt = prompts::transform(action, target)?;
        let reply = self.complete_text(prompt, text).await?;
        Ok(reply.trim().to_owned())
    }

    /// Suggests how a text goes on (continue-writing spec). Like
    /// `transform_text`, it changes nothing.
    pub async fn continue_writing(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        preceding_text: &str,
    ) -> AppResult<String> {
        self.require_document(caller, id, Role::Viewer).await?;
        if preceding_text.trim().is_empty() {
            return Ok(String::new());
        }
        let prompt = prompts::CONTINUE.to_owned();
        let reply = self.complete_text(prompt, preceding_text).await?;
        // A leading space stays, because it joins the texts.
        Ok(reply.trim_end().trim_matches('"').to_owned())
    }

    async fn complete_text(&self, prompt: String, text: &str) -> AppResult<String> {
        let messages = [
            LlmMessage::System(prompt),
            LlmMessage::User(text.to_owned()),
        ];
        Ok(self.llm.complete(&messages, &[], None).await?.text)
    }

    /// Merges `data` into a block.
    pub async fn update_block(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        block_id: &str,
        data: &Value,
    ) -> AppResult<()> {
        self.edit(caller, id, |state| {
            self.engine.update_block(state, block_id, data)
        })
        .await
    }

    pub async fn delete_block(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        block_id: &str,
    ) -> AppResult<()> {
        self.edit(caller, id, |state| {
            self.engine.delete_block(state, block_id)
        })
        .await
    }

    /// Replaces a block's type and data, keeping its id.
    pub async fn replace_block(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        block_id: &str,
        block: &Value,
    ) -> AppResult<()> {
        validate_block_type(block["type"].as_str().unwrap_or_default())?;
        self.edit(caller, id, |state| {
            self.engine.replace_block(state, block_id, block)
        })
        .await
    }

    /// Adds blocks at the end of a document.
    pub async fn apply_blocks(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        blocks: &[Value],
    ) -> AppResult<()> {
        self.insert_blocks(caller, id, blocks, None).await
    }

    /// Adds blocks after another block, or at the end.
    pub async fn insert_blocks(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        blocks: &[Value],
        after: Option<&str>,
    ) -> AppResult<()> {
        let blocks = self.prepare_blocks(blocks)?;
        self.edit(caller, id, |state| {
            self.engine.insert_blocks_after(state, after, &blocks)
        })
        .await
    }

    /// Adds the content of a file to a document and to the knowledge base.
    pub async fn ingest_file(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        file: SourceFile,
    ) -> AppResult<Vec<Value>> {
        let document = self.require_document(caller, id, Role::Editor).await?;
        let blocks = self
            .extractor
            .extract_blocks(&file.filename, file.content.clone())
            .await?;
        if !blocks.is_empty() {
            self.apply_blocks(caller, id, &blocks).await?;
        }
        let run = AgentRun {
            prompt: format!("ingest:{}", file.filename),
            tools_used: ["extract_file", "rag_ingest"].map(str::to_owned).to_vec(),
            outcome: Some(format!("{} blocks inserted", blocks.len())),
            ..self.new_run(caller, id)
        };
        self.knowledge
            .ingest_file(caller, &document.workspace_id, file, false)
            .await?;
        self.runs.add(&run).await?;
        Ok(blocks)
    }

    pub async fn run_history(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<AgentRun>> {
        self.require_document(caller, id, Role::Viewer).await?;
        self.runs.list_for_document(&caller.tenant_id, id).await
    }

    fn new_run(&self, caller: &CallerContext, id: &DocumentId) -> AgentRun {
        let now = self.clock.now();
        AgentRun {
            id: self.ids.new_id().into(),
            tenant_id: caller.tenant_id.clone(),
            user_id: caller.user_id.clone(),
            document_id: Some(id.clone()),
            model: self.model_name.clone(),
            prompt: String::new(),
            tools_used: Vec::new(),
            outcome: None,
            started_at: now,
            finished_at: Some(now),
        }
    }

    /// Applies an edit as the agent of the caller, who must be an editor.
    async fn edit(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        change: impl FnOnce(&[u8]) -> AppResult<Vec<u8>>,
    ) -> AppResult<()> {
        let state = self.realtime.current_state(caller, id).await?;
        let update = change(&state)?;
        let origin = format!("agent:{}", caller.user_id);
        self.realtime
            .apply(caller, id, &update, Some(&origin))
            .await
    }

    /// Repairs, splits and validates blocks written by a model.
    fn prepare_blocks(&self, blocks: &[Value]) -> AppResult<Vec<Value>> {
        let blocks: Vec<Value> = blocks
            .iter()
            .flat_map(|block| expand_block(self.ids.as_ref(), normalize_block(block.clone())))
            .collect();
        for block in &blocks {
            validate_block_type(block["type"].as_str().unwrap_or_default())?;
        }
        Ok(blocks)
    }

    /// The document and the messages that introduce it to the model.
    async fn open(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        instruction: &str,
    ) -> AppResult<(Document, Vec<LlmMessage>)> {
        let (document, content) = self.document_context(caller, id).await?;
        let mut system = prompts::SYSTEM.to_owned();
        if let Some(persona) = &self.persona {
            system += &persona
                .build_context(caller, &document.workspace_id, instruction)
                .await?;
        }
        let request = format!(
            "Open document '{}' (id: {id}).\nIts blocks:\n{content}\n\n{instruction}",
            document.title
        );
        let messages = vec![LlmMessage::System(system), LlmMessage::User(request)];
        Ok((document, messages))
    }

    async fn document_context(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<(Document, String)> {
        let document = self.require_document(caller, id, Role::Viewer).await?;
        let blocks = self.realtime.stored_blocks(id).await?;
        Ok((document, Self::render_document(&blocks)))
    }

    async fn require_document(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        role: Role,
    ) -> AppResult<Document> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        let document = document
            .filter(|document| !document.trashed)
            .ok_or_else(|| AppError::not_found("document not found"))?;
        self.access
            .require_document(caller, &document, role)
            .await?;
        Ok(document)
    }

    /// Stores a generated file and returns its URL.
    async fn store_file(
        &self,
        workspace: &WorkspaceId,
        content: Vec<u8>,
        content_type: String,
    ) -> AppResult<String> {
        let id = self.ids.new_id();
        let blob = Blob {
            key: format!("files/{workspace}/{id}"),
            content,
            content_type,
        };
        self.blobs.put(blob).await?;
        Ok(format!("/api/v1/workspaces/{workspace}/files/{id}"))
    }
}
