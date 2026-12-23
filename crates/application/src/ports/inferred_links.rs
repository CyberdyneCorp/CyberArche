//! Cache of the relationships a model found for each document (ai-inferred-links
//! spec). A record is valid while its hash matches the document's content.

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::{DocumentId, TenantId};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferredRelation {
    pub target_title: String,
    pub kind: String,
    /// From 0 to 100.
    pub confidence: i64,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferredLinkRecord {
    pub source_document_id: DocumentId,
    pub content_hash: String,
    pub computed_at: DateTime<Utc>,
    pub relations: Vec<InferredRelation>,
}

#[async_trait]
pub trait InferredLinkRepository: Send + Sync {
    /// The records that exist, by source document.
    async fn get_many(
        &self,
        tenant: &TenantId,
        sources: &[DocumentId],
    ) -> AppResult<HashMap<DocumentId, InferredLinkRecord>>;
    /// Adds or replaces a document's record.
    async fn put(&self, tenant: &TenantId, record: &InferredLinkRecord) -> AppResult<()>;
}
