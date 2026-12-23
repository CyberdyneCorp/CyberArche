use crate::support::*;
use cyberarche_application::ports::inferred_links::{
    InferredLinkRecord, InferredLinkRepository, InferredRelation,
};
use cyberarche_postgres::PostgresInferredLinks;
use serde_json::{Value, json};

fn relation(target_title: &str, kind: &str, confidence: i64, evidence: &str) -> InferredRelation {
    InferredRelation {
        target_title: target_title.into(),
        kind: kind.into(),
        confidence,
        evidence: evidence.into(),
    }
}

fn record(relations: Vec<InferredRelation>) -> InferredLinkRecord {
    InferredLinkRecord {
        source_document_id: "d-1".into(),
        content_hash: "hash-1".into(),
        computed_at: now(),
        relations,
    }
}

async fn links() -> Option<(TestDatabase, PostgresInferredLinks)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresInferredLinks(db.clone());
    Some((db, repository))
}

/// The relations read from a row with this payload.
async fn read(payload: Value) -> Option<Vec<InferredRelation>> {
    let (db, repository) = links().await?;
    repository.put(&acme(), &record(Vec::new())).await.unwrap();
    db.sql(&format!(
        "UPDATE document_inferred_links SET payload = '{payload}'"
    ))
    .await;
    let mut found = repository.get_many(&acme(), &["d-1".into()]).await.unwrap();
    Some(found.remove(&"d-1".into()).unwrap().relations)
}

#[tokio::test]
async fn get_many_returns_empty_without_querying_when_no_ids() {
    let Some((db, repository)) = links().await else {
        return;
    };
    db.close().await; // A query would fail now.
    assert!(repository.get_many(&acme(), &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn get_many_maps_rows_keyed_by_source_and_stringifies_ids() {
    let Some((_db, repository)) = links().await else {
        return;
    };
    let stored = record(vec![relation(
        "Limits",
        "depends_on",
        94,
        "builds on limits",
    )]);
    repository.put(&acme(), &stored).await.unwrap();
    let sources = ["d-1".into(), "d-2".into()];
    let found = repository.get_many(&acme(), &sources).await.unwrap();
    assert_eq!(found, [("d-1".into(), stored)].into());
    assert!(
        repository
            .get_many(&globex(), &sources)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn get_many_parses_payload_delivered_as_json_string() {
    let payload =
        json!([{"target_title": "T", "type": "cites", "confidence": 50, "evidence": "e"}]);
    let Some(relations) = read(payload).await else {
        return;
    };
    assert_eq!(relations, [relation("T", "cites", 50, "e")]);
}

#[tokio::test]
async fn get_many_treats_null_payload_as_no_relations() {
    let Some(relations) = read(Value::Null).await else {
        return;
    };
    assert!(relations.is_empty());
}

#[tokio::test]
async fn get_many_defaults_missing_relation_fields() {
    let Some(relations) = read(json!([{}])).await else {
        return;
    };
    assert_eq!(relations, [relation("", "", 0, "")]);
}

#[tokio::test]
async fn get_many_coerces_relation_field_types() {
    let payload = json!([{"target_title": 7, "type": null, "confidence": "88", "evidence": 1.5}]);
    let Some(relations) = read(payload).await else {
        return;
    };
    assert_eq!(relations, [relation("7", "None", 88, "1.5")]);
}

#[tokio::test]
async fn put_upserts_record_with_json_payload() {
    let Some((db, repository)) = links().await else {
        return;
    };
    repository.put(&acme(), &record(Vec::new())).await.unwrap();
    let mut changed = record(vec![relation("Limits", "explains", 70, "ev")]);
    changed.content_hash = "hash-9".into();
    changed.computed_at = minutes_later(1);
    repository.put(&acme(), &changed).await.unwrap();

    let payload = db
        .text("SELECT payload::text FROM document_inferred_links")
        .await;
    let payload: Value = serde_json::from_str(&payload).unwrap();
    let expected = json!([
        {"target_title": "Limits", "type": "explains", "confidence": 70, "evidence": "ev"}
    ]);
    assert_eq!(payload, expected);
    let found = repository.get_many(&acme(), &["d-1".into()]).await.unwrap();
    assert_eq!(found, [("d-1".into(), changed)].into());
}

#[tokio::test]
async fn put_with_no_relations_stores_empty_json_array() {
    let Some((db, repository)) = links().await else {
        return;
    };
    repository.put(&acme(), &record(Vec::new())).await.unwrap();
    assert_eq!(
        db.text("SELECT payload::text FROM document_inferred_links")
            .await,
        "[]"
    );
}
