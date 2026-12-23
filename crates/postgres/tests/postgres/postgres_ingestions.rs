use crate::support::*;
use cyberarche_application::ports::rag::{IngestionRecord, IngestionRepository, RagTaskStatus};
use cyberarche_application::ports::repositories::WorkspaceRepository;
use cyberarche_postgres::{PostgresIngestions, PostgresWorkspaces};

fn record(task_id: &str, status: RagTaskStatus) -> IngestionRecord {
    IngestionRecord {
        task_id: task_id.into(),
        workspace_id: ws_1(),
        filename: "notes.pdf".into(),
        content_hash: "hash-1".into(),
        status,
        created_at: now(),
        error: None,
    }
}

async fn ingestions() -> Option<(TestDatabase, PostgresIngestions)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresIngestions(db.clone());
    Some((db, repository))
}

#[tokio::test]
async fn add_inserts_all_columns_with_status_value() {
    let Some((db, repository)) = ingestions().await else {
        return;
    };
    let mut failed = record("task-1", RagTaskStatus::Processing);
    failed.error = Some("oops".into());
    repository.add(&failed).await.unwrap();
    let stored = "SELECT concat_ws('|', task_id, workspace_id, filename, content_hash, status,
                      error) FROM ingestion_tasks";
    assert_eq!(
        db.text(stored).await,
        "task-1|ws-1|notes.pdf|hash-1|processing|oops"
    );
}

#[tokio::test]
async fn get_maps_row_to_record() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    let mut failed = record("task-1", RagTaskStatus::Failed);
    failed.error = Some("boom".into());
    repository.add(&failed).await.unwrap();
    assert_eq!(
        repository.get(&ws_1(), "task-1").await.unwrap(),
        Some(failed)
    );
    assert_eq!(
        repository.get(&"ws-2".into(), "task-1").await.unwrap(),
        None
    );
}

#[tokio::test]
async fn get_returns_none_when_missing() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    assert_eq!(repository.get(&ws_1(), "task-404").await.unwrap(), None);
}

#[tokio::test]
async fn by_hash_returns_latest_record_for_hash() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    let mut latest = record("task-2", RagTaskStatus::Completed);
    latest.created_at = minutes_later(1);
    for record in [&latest, &record("task-1", RagTaskStatus::Failed)] {
        repository.add(record).await.unwrap();
    }
    assert_eq!(
        repository.by_hash(&ws_1(), "hash-1").await.unwrap(),
        Some(latest)
    );
}

#[tokio::test]
async fn by_hash_returns_none_when_missing() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    assert_eq!(repository.by_hash(&ws_1(), "hash-404").await.unwrap(), None);
}

#[tokio::test]
async fn by_task_id_looks_up_across_workspaces() {
    let Some((db, repository)) = ingestions().await else {
        return;
    };
    PostgresWorkspaces(db.clone())
        .add(&workspace("ws-2"))
        .await
        .unwrap();
    let mut elsewhere = record("task-1", RagTaskStatus::Converting);
    elsewhere.workspace_id = "ws-2".into();
    repository.add(&elsewhere).await.unwrap();
    assert_eq!(
        repository.by_task_id("task-1").await.unwrap(),
        Some(elsewhere)
    );
}

#[tokio::test]
async fn by_task_id_returns_none_when_missing() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    assert_eq!(repository.by_task_id("task-404").await.unwrap(), None);
}

#[tokio::test]
async fn list_for_workspace_maps_every_row() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    let first = record("task-1", RagTaskStatus::Completed);
    let mut second = record("task-2", RagTaskStatus::Pending);
    second.created_at = minutes_later(1);
    for record in [&second, &first] {
        repository.add(record).await.unwrap();
    }
    assert_eq!(
        repository.list_for_workspace(&ws_1()).await.unwrap(),
        [first, second]
    );
}

#[tokio::test]
async fn list_for_workspace_returns_empty_list() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    assert!(
        repository
            .list_for_workspace(&"ws-empty".into())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn update_writes_status_and_error_by_task_id() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    repository
        .add(&record("task-1", RagTaskStatus::Pending))
        .await
        .unwrap();
    let mut failed = record("task-1", RagTaskStatus::Failed);
    failed.error = Some("parse error".into());
    repository.update(&failed).await.unwrap();
    assert_eq!(repository.by_task_id("task-1").await.unwrap(), Some(failed));
}

#[tokio::test]
async fn delete_by_filename_scopes_to_workspace() {
    let Some((_db, repository)) = ingestions().await else {
        return;
    };
    let mut other = record("task-2", RagTaskStatus::Pending);
    other.filename = "other.pdf".into();
    for record in [&record("task-1", RagTaskStatus::Pending), &other] {
        repository.add(record).await.unwrap();
    }
    repository
        .delete_by_filename(&"ws-2".into(), "notes.pdf")
        .await
        .unwrap();
    assert_eq!(
        repository.list_for_workspace(&ws_1()).await.unwrap().len(),
        2
    );
    repository
        .delete_by_filename(&ws_1(), "notes.pdf")
        .await
        .unwrap();
    assert_eq!(
        repository.list_for_workspace(&ws_1()).await.unwrap(),
        [other]
    );
}
