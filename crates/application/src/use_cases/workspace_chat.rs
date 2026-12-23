//! Chat over a whole workspace (ai-agent spec). It answers from the knowledge
//! base and matching documents, and has no tools, so it cannot change anything.

use super::agent::{ChatTurn, history_messages};
use super::agent_persona::AgentPersonaUseCases;
use super::search::{SearchHit, SearchUseCases};
use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::llm::{Llm, LlmMessage};
use crate::ports::rag::{Rag, RagQueryMode};
use crate::ports::repositories::WorkspaceRepository;
use cyberarche_domain::DomainError;
use cyberarche_domain::ids::{DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use std::sync::Arc;

const MAX_HISTORY_TURNS: usize = 8;
const SEARCH_LIMIT: usize = 5;
const SNIPPET_CHARS: usize = 400;

const SYSTEM_PROMPT: &str = "You are CyberArche's workspace assistant. Answer using ONLY the \
    provided workspace knowledge and document snippets; if the answer is not in them, say you \
    don't know. You are READ-ONLY: you cannot edit documents, and you must never claim to have \
    changed anything. Cite the source document titles you drew from.";

/// A document that the answer is based on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSource {
    pub id: DocumentId,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatAnswer {
    pub text: String,
    pub sources: Vec<ChatSource>,
}

pub struct WorkspaceChatUseCases {
    pub llm: Arc<dyn Llm>,
    pub rag: Arc<dyn Rag>,
    pub workspaces: Arc<dyn WorkspaceRepository>,
    pub search: Arc<SearchUseCases>,
    pub access: AccessControl,
    pub persona: Arc<AgentPersonaUseCases>,
}

impl WorkspaceChatUseCases {
    pub async fn ask(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        instruction: &str,
        history: &[ChatTurn],
    ) -> AppResult<ChatAnswer> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let knowledge = self.knowledge(caller, workspace, instruction).await?;
        let hits = self
            .search
            .search(caller, workspace, instruction, SEARCH_LIMIT)
            .await?;
        let persona = self
            .persona
            .build_context(caller, workspace, instruction)
            .await?;
        let mut messages = vec![LlmMessage::System(format!("{SYSTEM_PROMPT}{persona}"))];
        messages.extend(history_messages(history, MAX_HISTORY_TURNS));
        let grounding = grounding(&knowledge, &hits);
        messages.push(LlmMessage::User(format!("{instruction}\n\n{grounding}")));
        let response = self.llm.complete(&messages, &[], None).await?;
        let source = |hit: SearchHit| ChatSource {
            id: hit.document.id,
            title: hit.document.title,
        };
        Ok(ChatAnswer {
            text: response.text,
            sources: hits.into_iter().map(source).collect(),
        })
    }

    /// What the knowledge base says; empty when the workspace has none yet.
    async fn knowledge(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        instruction: &str,
    ) -> AppResult<String> {
        let workspace = self.workspaces.get(&caller.tenant_id, workspace).await?;
        let Some(slug) = workspace.and_then(|workspace| workspace.rag_project_slug) else {
            return Ok(String::new());
        };
        match self
            .rag
            .query(&slug, instruction, RagQueryMode::Hybrid)
            .await
        {
            Err(AppError::Domain(DomainError::NotFound(_))) => Ok(String::new()),
            result => result,
        }
    }
}

fn grounding(knowledge: &str, hits: &[SearchHit]) -> String {
    let mut parts = Vec::new();
    if !knowledge.trim().is_empty() {
        parts.push(format!("Workspace knowledge base:\n{}", knowledge.trim()));
    }
    if !hits.is_empty() {
        let lines: Vec<String> = hits.iter().map(hit_line).collect();
        parts.push(format!("Relevant documents:\n{}", lines.join("\n")));
    }
    if parts.is_empty() {
        return "Grounding: (no workspace knowledge or matching documents found)".to_owned();
    }
    format!("Grounding:\n{}", parts.join("\n\n"))
}

fn hit_line(hit: &SearchHit) -> String {
    let line = format!("- {} (id: {})", hit.document.title, hit.document.id);
    match hit.snippet.trim() {
        "" => line,
        snippet => {
            let snippet: String = snippet.chars().take(SNIPPET_CHARS).collect();
            format!("{line}: {snippet}")
        }
    }
}
