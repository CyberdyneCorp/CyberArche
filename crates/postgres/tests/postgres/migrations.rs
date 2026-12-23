use crate::support::{EmptyDatabase, TestDatabase, run_sql};
use cyberarche_postgres::{Database, migrate};
use std::fs;
use std::path::Path;

/// The files `scripts/migrate.py` applies, in its order.
fn migration_files() -> Vec<String> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../db/migrations");
    let entries = fs::read_dir(directory).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.filter(|name| name.ends_with(".sql")).collect();
    names.sort();
    names
}

#[tokio::test]
async fn migrating_applies_every_file_once() {
    let Some(db) = EmptyDatabase::create().await else {
        return;
    };
    assert_eq!(migrate(&db.url).await.unwrap(), migration_files());
    assert!(migrate(&db.url).await.unwrap().is_empty());
    let database = Database::connect(&db.url).await.unwrap();
    assert_eq!(
        database.applied_migrations().await.unwrap(),
        migration_files()
    );
    database.close().await;
}

/// A database that the Python script migrated is left as it is.
#[tokio::test]
async fn migrating_continues_after_recorded_migrations() {
    let Some(db) = EmptyDatabase::create().await else {
        return;
    };
    let files = migration_files();
    let (last, earlier) = files.split_last().unwrap();
    let recorded: Vec<String> = earlier.iter().map(|name| format!("('{name}')")).collect();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../db/migrations");
    for name in earlier {
        run_sql(&db.url, fs::read_to_string(directory.join(name)).unwrap()).await;
    }
    let table = "CREATE TABLE schema_migrations (
        name TEXT PRIMARY KEY, applied_at TIMESTAMPTZ NOT NULL DEFAULT now())";
    let record = format!(
        "INSERT INTO schema_migrations (name) VALUES {}",
        recorded.join(",")
    );
    run_sql(&db.url, format!("{table}; {record}")).await;
    assert_eq!(migrate(&db.url).await.unwrap(), std::slice::from_ref(last));
}

#[tokio::test]
async fn replicas_that_start_together_migrate_once() {
    let Some(db) = EmptyDatabase::create().await else {
        return;
    };
    let (first, second) = tokio::join!(migrate(&db.url), migrate(&db.url));
    let mut applied = [first.unwrap().len(), second.unwrap().len()];
    applied.sort_unstable();
    assert_eq!(applied, [0, migration_files().len()]);
}

#[tokio::test]
async fn a_failed_migration_is_named_and_not_recorded() {
    let Some(db) = EmptyDatabase::create().await else {
        return;
    };
    run_sql(&db.url, "CREATE TABLE workspaces (id INT)".to_owned()).await;
    let error = migrate(&db.url).await.unwrap_err();
    assert!(error.to_string().contains(&migration_files()[0]), "{error}");
    let database = Database::connect(&db.url).await.unwrap();
    assert!(database.applied_migrations().await.unwrap().is_empty());
    database.close().await;
}

#[tokio::test]
async fn an_unreachable_server_is_an_error() {
    let url = "postgresql://nobody:nothing@127.0.0.1:1/none";
    assert!(migrate(url).await.is_err());
}

#[tokio::test]
async fn test_databases_are_independent() {
    let Some(first) = TestDatabase::seeded().await else {
        return;
    };
    let Some(second) = TestDatabase::create().await else {
        return;
    };
    let count = "SELECT count(*)::text FROM workspaces";
    assert_eq!(
        (first.text(count).await, second.text(count).await),
        ("1".into(), "0".into())
    );
}
