//! Backlinks and link graphs (document-links and ai-inferred-links specs).
//!
//! `[[title]]` in a document links to the document with that title. Links are
//! read from the documents on demand.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::inferred_links::{InferredLinkRecord, InferredLinkRepository, InferredRelation};
use crate::ports::llm::{Llm, LlmMessage};
use crate::ports::repositories::DocumentRepository;
use crate::ports::telemetry::Clock;
use crate::use_cases::block_text::{block_texts, document_text};
use crate::use_cases::realtime::RealtimeUseCases;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::pyvalue::py_str;
use indexmap::IndexSet;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

static WIKILINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\[\]]+)\]\]").expect("valid pattern"));

const TEXT: &[&str] = &["text"];

const RELATION_KINDS: [&str; 6] = [
    "depends_on",
    "explains",
    "cites",
    "similar",
    "contradicts",
    "mentions",
];
const MIN_CONFIDENCE: i64 = 60;
/// How many documents one request may classify, and how many titles a prompt
/// lists. The rest wait for a later request.
const MAX_INFERRED: usize = 40;
const PROMPT_CHARS: usize = 1500;
const EVIDENCE_CHARS: usize = 280;

const INFER_SYSTEM: &str = r#"You classify how one document relates to others in a knowledge base. Given a source document and a list of other document titles, output only the OTHER documents the source has a meaningful relationship to. Relationship types: depends_on (the source needs it as a prerequisite), explains (the source expands or explains it), cites (the source references it as a source), similar (same topic/overlapping content), contradicts (conflicting claims), mentions (referenced in passing). Reply ONLY with a JSON array of objects {"target": "<exact other title>", "type": "<type>", "confidence": <0-100>, "evidence": "<short reason or quote>"}. Include a relationship only when confidence >= 60. If there are none, reply with []."#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    pub id: DocumentId,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub source: DocumentId,
    pub target: DocumentId,
    /// "links_to", or the kind of an inferred relationship.
    pub kind: String,
    pub confidence: i64,
    pub evidence: String,
    pub inferred: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphScope {
    Teamspace(TeamspaceId),
    Folder(FolderId),
}

/// Titles are compared without case or surrounding space.
fn title_key(title: &str) -> String {
    title.trim().to_lowercase()
}

fn linked_titles(blocks: &[Value]) -> IndexSet<String> {
    let mut titles = IndexSet::new();
    for text in blocks.iter().flat_map(|block| block_texts(block, TEXT)) {
        titles.extend(
            WIKILINK
                .captures_iter(&text)
                .map(|link| title_key(&link[1])),
        );
    }
    titles.shift_remove("");
    titles
}

/// A graph under construction. Links to the document itself, links that leave the
/// scope and duplicates are dropped.
struct GraphBuilder {
    ids_by_title: HashMap<String, DocumentId>,
    in_scope: HashSet<DocumentId>,
    edges: Vec<GraphEdge>,
}

impl GraphBuilder {
    fn add(&mut self, source: &DocumentId, title: &str, relation: Option<&InferredRelation>) {
        let Some(target) = self.ids_by_title.get(&title_key(title)) else {
            return;
        };
        let kind = relation.map_or("links_to", |relation| &relation.kind);
        let known = |edge: &GraphEdge| {
            edge.source == *source && edge.target == *target && edge.kind == kind
        };
        if target == source || !self.in_scope.contains(target) || self.edges.iter().any(known) {
            return;
        }
        self.edges.push(GraphEdge {
            source: source.clone(),
            target: target.clone(),
            kind: kind.to_owned(),
            confidence: relation.map_or(100, |relation| relation.confidence),
            evidence: relation
                .map(|relation| relation.evidence.clone())
                .unwrap_or_default(),
            inferred: relation.is_some(),
        });
    }

    fn finish(self, documents: Vec<Document>) -> LinkGraph {
        let node = |document: Document| GraphNode {
            id: document.id,
            title: document.title,
        };
        LinkGraph {
            nodes: documents.into_iter().map(node).collect(),
            edges: self.edges,
        }
    }
}

fn confidence(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or(number.as_f64().map(|number| number as i64))
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// Reads the JSON list in a model's answer. Keeps confident relationships of a
/// known kind to one of `titles`.
fn parse_relations(answer: &str, titles: &HashSet<String>) -> Vec<InferredRelation> {
    let json = answer
        .find('[')
        .zip(answer.rfind(']'))
        .and_then(|(from, to)| answer.get(from..=to));
    let items: Vec<Value> = json
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    let mut seen = HashSet::new();
    let mut relations = Vec::new();
    for item in items.iter().filter(|item| item.is_object()) {
        let text = |key| item.get(key).map(py_str).unwrap_or_default();
        let (target_title, kind) = (
            text("target").trim().to_owned(),
            text("type").trim().to_owned(),
        );
        let confidence = confidence(item.get("confidence"));
        let target = title_key(&target_title);
        if RELATION_KINDS.contains(&kind.as_str())
            && confidence >= MIN_CONFIDENCE
            && titles.contains(&target)
            && seen.insert((target, kind.clone()))
        {
            let evidence = text("evidence").chars().take(EVIDENCE_CHARS).collect();
            let confidence = confidence.min(100);
            relations.push(InferredRelation {
                target_title,
                kind,
                confidence,
                evidence,
            });
        }
    }
    relations
}

pub struct LinksUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub realtime: Arc<RealtimeUseCases>,
    pub access: AccessControl,
    pub llm: Arc<dyn Llm>,
    pub inferred: Arc<dyn InferredLinkRepository>,
    pub clock: Arc<dyn Clock>,
}

impl LinksUseCases {
    /// Documents of the same workspace that link to this one.
    pub async fn backlinks(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<Document>> {
        let target = self.documents.get(&caller.tenant_id, id).await?;
        let target = target
            .filter(|document| !document.trashed)
            .ok_or_else(|| AppError::not_found("document not found"))?;
        self.access
            .require_document(caller, &target, Role::Viewer)
            .await?;
        let wanted = title_key(&target.title);
        let all = self
            .documents
            .list_in_workspace(&caller.tenant_id, &target.workspace_id)
            .await?;
        let mut linking = Vec::new();
        for document in self.access.visible(caller, all, usize::MAX).await? {
            if document.id != target.id
                && linked_titles(&self.realtime.stored_blocks(&document.id).await?)
                    .contains(&wanted)
            {
                linking.push(document);
            }
        }
        Ok(linking)
    }

    /// The explicit links among the documents of a teamspace or folder.
    pub async fn graph(&self, caller: &CallerContext, scope: &GraphScope) -> AppResult<LinkGraph> {
        let documents = self.scoped(caller, scope).await?;
        let (graph, _) = self.explicit(caller, &documents).await?;
        Ok(graph.finish(documents))
    }

    /// The same graph plus the relationships a model finds. Results are cached,
    /// so only documents whose content changed are classified again.
    pub async fn inferred_graph(
        &self,
        caller: &CallerContext,
        scope: &GraphScope,
    ) -> AppResult<LinkGraph> {
        let documents = self.scoped(caller, scope).await?;
        let (mut graph, texts) = self.explicit(caller, &documents).await?;
        self.infer(caller, &documents, &texts, &mut graph).await?;
        Ok(graph.finish(documents))
    }

    async fn scoped(&self, caller: &CallerContext, scope: &GraphScope) -> AppResult<Vec<Document>> {
        let tenant = &caller.tenant_id;
        let documents = match scope {
            GraphScope::Teamspace(id) => self.documents.list_for_teamspace(tenant, id).await?,
            GraphScope::Folder(id) => self.documents.list_for_folder(tenant, id).await?,
        };
        self.access.visible(caller, documents, usize::MAX).await
    }

    /// The graph of explicit links, and the text of each document.
    async fn explicit(
        &self,
        caller: &CallerContext,
        documents: &[Document],
    ) -> AppResult<(GraphBuilder, Vec<String>)> {
        let ids_by_title = match documents.first() {
            Some(document) => self.ids_by_title(caller, &document.workspace_id).await?,
            None => HashMap::new(),
        };
        let in_scope = documents
            .iter()
            .map(|document| document.id.clone())
            .collect();
        let mut graph = GraphBuilder {
            ids_by_title,
            in_scope,
            edges: Vec::new(),
        };
        let mut texts = Vec::new();
        for document in documents {
            let blocks = self.realtime.stored_blocks(&document.id).await?;
            for title in linked_titles(&blocks) {
                graph.add(&document.id, &title, None);
            }
            texts.push(document_text(&blocks, TEXT));
        }
        Ok((graph, texts))
    }

    /// The first document with each title in the workspace.
    async fn ids_by_title(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<HashMap<String, DocumentId>> {
        let mut ids = HashMap::new();
        for document in self
            .documents
            .list_in_workspace(&caller.tenant_id, workspace)
            .await?
        {
            ids.entry(title_key(&document.title)).or_insert(document.id);
        }
        ids.remove("");
        Ok(ids)
    }

    async fn infer(
        &self,
        caller: &CallerContext,
        documents: &[Document],
        texts: &[String],
        graph: &mut GraphBuilder,
    ) -> AppResult<()> {
        let ids: Vec<DocumentId> = documents
            .iter()
            .map(|document| document.id.clone())
            .collect();
        let mut cached = self.inferred.get_many(&caller.tenant_id, &ids).await?;
        let mut classified = 0;
        for (document, text) in documents.iter().zip(texts) {
            let content_hash = hex::encode(Sha256::digest(text));
            let hit = cached
                .remove(&document.id)
                .filter(|hit| hit.content_hash == content_hash);
            let relations = match hit {
                Some(hit) => hit.relations,
                None if classified >= MAX_INFERRED => continue,
                None => {
                    classified += 1;
                    self.classify(caller, document, text, content_hash, documents)
                        .await?
                }
            };
            for relation in &relations {
                graph.add(&document.id, &relation.target_title, Some(relation));
            }
        }
        Ok(())
    }

    /// Asks the model about one document and caches the answer. A failed request
    /// finds nothing and is not cached, so a later request tries again.
    async fn classify(
        &self,
        caller: &CallerContext,
        document: &Document,
        text: &str,
        content_hash: String,
        documents: &[Document],
    ) -> AppResult<Vec<InferredRelation>> {
        let others: Vec<&str> = documents
            .iter()
            .filter(|other| other.id != document.id)
            .map(|other| other.title.as_str())
            .collect();
        let relations = if others.is_empty() || text.trim().is_empty() {
            Vec::new()
        } else {
            let prompt = prompt(&document.title, text, &others);
            let messages = [
                LlmMessage::System(INFER_SYSTEM.to_owned()),
                LlmMessage::User(prompt),
            ];
            match self.llm.complete(&messages, &[], Some("minimal")).await {
                Ok(answer) => {
                    let titles = others.iter().map(|title| title_key(title)).collect();
                    parse_relations(&answer.text, &titles)
                }
                Err(error) => {
                    tracing::warn!(document = %document.id, %error, "link inference failed");
                    return Ok(Vec::new());
                }
            }
        };
        let record = InferredLinkRecord {
            source_document_id: document.id.clone(),
            content_hash,
            computed_at: self.clock.now(),
            relations,
        };
        self.inferred.put(&caller.tenant_id, &record).await?;
        Ok(record.relations)
    }
}

fn prompt(title: &str, text: &str, others: &[&str]) -> String {
    let text: String = text.chars().take(PROMPT_CHARS).collect();
    let listed: Vec<String> = others
        .iter()
        .take(MAX_INFERRED)
        .map(|title| format!("- {title}"))
        .collect();
    let listed = listed.join("\n");
    format!(
        "Document: \"{title}\"\n{text}\n\nOther documents in this folder:\n{listed}\n\n\
         Return the relationships as a JSON array."
    )
}
