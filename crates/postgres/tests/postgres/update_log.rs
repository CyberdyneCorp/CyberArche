use crate::support::TestDatabase;
use cyberarche_application::ports::crdt::{LoggedUpdate, UpdateLog};
use cyberarche_postgres::PostgresUpdateLog;

async fn log() -> Option<(TestDatabase, PostgresUpdateLog)> {
    let db = TestDatabase::seeded().await?;
    let log = PostgresUpdateLog(db.clone());
    Some((db, log))
}

fn updates(logged: &[LoggedUpdate]) -> Vec<&[u8]> {
    logged
        .iter()
        .map(|update| update.update.as_slice())
        .collect()
}

#[tokio::test]
async fn append_inserts_and_returns_the_logged_update() {
    let Some((_db, log)) = log().await else {
        return;
    };
    let document = "d-1".into();
    let logged = log
        .append(&document, &[0, 255, 7], Some("alice"))
        .await
        .unwrap();
    assert_eq!(logged.document_id, document);
    assert_eq!(logged.update, [0, 255, 7]);
    assert_eq!(logged.origin.as_deref(), Some("alice"));
    assert_eq!(log.list_for_document(&document).await.unwrap(), [logged]);
}

#[tokio::test]
async fn append_preserves_a_none_origin() {
    let Some((_db, log)) = log().await else {
        return;
    };
    let logged = log.append(&"d-1".into(), b"u1", None).await.unwrap();
    assert_eq!(logged.origin, None);
}

#[tokio::test]
async fn list_for_document_maps_rows_in_sequence_order() {
    let Some((_db, log)) = log().await else {
        return;
    };
    let document = "d-1".into();
    for update in [b"u1", b"u2", b"u3"] {
        log.append(&document, update, None).await.unwrap();
    }
    let listed = log.list_for_document(&document).await.unwrap();
    assert_eq!(updates(&listed), [b"u1", b"u2", b"u3"]);
    assert!(listed.is_sorted_by(|a, b| a.seq < b.seq));
}

#[tokio::test]
async fn list_for_document_empty_log() {
    let Some((_db, log)) = log().await else {
        return;
    };
    assert!(
        log.list_for_document(&"d-1".into())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn count_scopes_to_the_document() {
    let Some((_db, log)) = log().await else {
        return;
    };
    for document in ["d-1", "d-1", "d-2"] {
        log.append(&document.into(), b"u", None).await.unwrap();
    }
    assert_eq!(log.count(&"d-1".into()).await.unwrap(), 2);
}

#[tokio::test]
async fn replace_with_deletes_then_inserts_inside_one_transaction() {
    let Some((db, log)) = log().await else { return };
    let document = "d-1".into();
    log.append(&document, b"u1", None).await.unwrap();
    let merged = log.append(&document, b"u2", None).await.unwrap();
    // Arrives while the first two are being merged, so it must stay.
    log.append(&document, b"u3", None).await.unwrap();
    log.append(&"d-2".into(), b"other", None).await.unwrap();

    log.replace_with(&document, b"merged", merged.seq)
        .await
        .unwrap();
    let left = log.list_for_document(&document).await.unwrap();
    assert_eq!(updates(&left), [b"u3".as_slice(), b"merged"]);
    assert_eq!(left[1].origin.as_deref(), Some("compaction"));
    assert_eq!(log.count(&"d-2".into()).await.unwrap(), 1);

    db.sql(
        "ALTER TABLE crdt_updates ADD CHECK (origin IS NULL OR origin <> 'compaction') NOT VALID",
    )
    .await;
    let failed = log.replace_with(&document, b"again", i64::MAX).await;
    assert!(failed.is_err());
    assert_eq!(
        log.count(&document).await.unwrap(),
        2,
        "the delete is rolled back"
    );
}
