//! Full-text search over titles and content (document-search spec). It scans the
//! workspace's documents, so there is no index to maintain.

use crate::authz::AccessControl;
use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::repositories::DocumentRepository;
use crate::use_cases::block_text::document_text;
use crate::use_cases::realtime::RealtimeUseCases;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use std::sync::Arc;

/// Characters of context on each side of a match.
const SNIPPET_PAD: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub document: Document,
    /// "title" or "content".
    pub field: &'static str,
    /// Text around a content match; empty for a title match.
    pub snippet: String,
}

pub struct SearchUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub realtime: Arc<RealtimeUseCases>,
    pub access: AccessControl,
}

/// The text around the first match on one line, or `None` without a match.
fn snippet(text: &str, needle: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let at = lower[..lower.find(needle)?].chars().count();
    let start = at.saturating_sub(SNIPPET_PAD);
    let end = at + needle.chars().count() + SNIPPET_PAD;
    let body: String = text.chars().skip(start).take(end - start).collect();
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let before = if start > 0 { "…" } else { "" };
    let after = if end < text.chars().count() {
        "…"
    } else {
        ""
    };
    Some(format!("{before}{body}{after}"))
}

impl SearchUseCases {
    /// Documents the caller may view whose title or content contains the query.
    /// A blank query finds nothing.
    pub async fn search(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<SearchHit>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let needle = query.trim().to_lowercase();
        let mut hits = Vec::new();
        if needle.is_empty() {
            return Ok(hits);
        }
        for document in self
            .documents
            .list_in_workspace(&caller.tenant_id, workspace)
            .await?
        {
            if hits.len() >= limit {
                break;
            }
            if self
                .access
                .document_role(caller, &document)
                .await?
                .is_some()
            {
                hits.extend(self.hit(document, &needle).await?);
            }
        }
        Ok(hits)
    }

    async fn hit(&self, document: Document, needle: &str) -> AppResult<Option<SearchHit>> {
        if document.title.to_lowercase().contains(needle) {
            return Ok(Some(SearchHit {
                document,
                field: "title",
                snippet: String::new(),
            }));
        }
        let blocks = self.realtime.stored_blocks(&document.id).await?;
        let text = document_text(&blocks, &["text", "source"]);
        let hit = |snippet| SearchHit {
            document,
            field: "content",
            snippet,
        };
        Ok(snippet(&text, needle).map(hit))
    }
}
