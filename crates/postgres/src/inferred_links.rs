use crate::PostgresInferredLinks;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::inferred_links::{
    InferredLinkRecord, InferredLinkRepository, InferredRelation,
};
use cyberarche_domain::ids::{DocumentId, TenantId};
use cyberarche_domain::pyvalue::py_str;
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::query;
use sqlx::types::Json;
use std::collections::HashMap;

#[derive(Serialize)]
struct StoredRelation<'a> {
    target_title: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    confidence: i64,
    evidence: &'a str,
}

impl<'a> From<&'a InferredRelation> for StoredRelation<'a> {
    fn from(relation: &'a InferredRelation) -> Self {
        Self {
            target_title: &relation.target_title,
            kind: &relation.kind,
            confidence: relation.confidence,
            evidence: &relation.evidence,
        }
    }
}

/// Reads a stored relation, whose values came from a model and may have any type.
fn read_relation(stored: &Map<String, Value>) -> InferredRelation {
    let text = |key: &str| stored.get(key).map(py_str).unwrap_or_default();
    InferredRelation {
        target_title: text("target_title"),
        kind: text("type"),
        confidence: stored.get("confidence").map_or(0, read_confidence),
        evidence: text("evidence"),
    }
}

fn read_confidence(stored: &Value) -> i64 {
    match stored {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|number| number as i64))
            .unwrap_or_default(),
        Value::String(text) => text.trim().parse().unwrap_or_default(),
        _ => 0,
    }
}

impl Record for InferredLinkRecord {
    fn read(row: &Columns) -> AppResult<Self> {
        let relations: Vec<Map<String, Value>> = row.json("payload")?;
        Ok(Self {
            source_document_id: row.id("source_document_id")?,
            content_hash: row.get("content_hash")?,
            computed_at: row.get("computed_at")?,
            relations: relations.iter().map(read_relation).collect(),
        })
    }
}

#[async_trait]
impl InferredLinkRepository for PostgresInferredLinks {
    async fn get_many(
        &self,
        tenant: &TenantId,
        sources: &[DocumentId],
    ) -> AppResult<HashMap<DocumentId, InferredLinkRecord>> {
        if sources.is_empty() {
            return Ok(HashMap::new());
        }
        let sources: Vec<&str> = sources.iter().map(DocumentId::as_str).collect();
        let select = query(
            "SELECT * FROM document_inferred_links
             WHERE tenant_id = $1 AND source_document_id = ANY($2)",
        );
        let records: Vec<InferredLinkRecord> = self
            .0
            .all(select.bind(tenant.as_str()).bind(sources))
            .await?;
        let keyed = records.into_iter();
        Ok(keyed
            .map(|record| (record.source_document_id.clone(), record))
            .collect())
    }

    async fn put(&self, tenant: &TenantId, record: &InferredLinkRecord) -> AppResult<()> {
        let relations: Vec<_> = record.relations.iter().map(StoredRelation::from).collect();
        let upsert = query(
            "INSERT INTO document_inferred_links
                 (source_document_id, tenant_id, content_hash, computed_at, payload)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (source_document_id) DO UPDATE
                 SET tenant_id = EXCLUDED.tenant_id,
                     content_hash = EXCLUDED.content_hash,
                     computed_at = EXCLUDED.computed_at,
                     payload = EXCLUDED.payload",
        )
        .bind(record.source_document_id.as_str())
        .bind(tenant.as_str())
        .bind(&record.content_hash)
        .bind(record.computed_at)
        .bind(Json(relations));
        self.0.execute(upsert).await?;
        Ok(())
    }
}
