use crate::support::{EmptyDatabase, TestDatabase, run_sql};
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_domain::ids::FolderId;
use cyberarche_postgres::{Database, PostgresDocuments, PostgresFolders, migrate};
use std::fs;
use std::path::Path;

/// The migration files, in the order they are applied.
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

/// Runs the migration files before `name`, without recording them.
async fn run_files_before(url: &str, name: &str) {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../db/migrations");
    for file in migration_files().iter().filter(|file| file.as_str() < name) {
        run_sql(url, fs::read_to_string(directory.join(file)).unwrap()).await;
    }
}

/// Existing items belong to their creators, and sub-documents join the folder of
/// their parent only where that changes nobody's access.
#[tokio::test]
async fn migration_0025_gives_existing_items_an_owner() {
    let Some(db) = EmptyDatabase::create().await else {
        return;
    };
    run_files_before(&db.url, "0025").await;
    let document = |id: &str, parent: &str, author: &str, teamspace: &str, folder: &str| {
        let text = |value: &str| match value {
            "" => "NULL".to_owned(),
            value => format!("'{value}'"),
        };
        format!(
            "INSERT INTO documents (id, workspace_id, tenant_id, title, parent_id, created_by,
                 created_at, updated_at, teamspace_id, folder_id)
             VALUES ('{id}', 'ws', 'acme', 'Doc', {}, '{author}', now(), now(), {}, {});",
            text(parent),
            text(teamspace),
            text(folder)
        )
    };
    let documents = [
        document("mine", "", "alice", "", "private"),
        document("mine-below", "mine", "alice", "", ""),
        document("mine-deep", "mine-below", "alice", "", ""),
        document("mine-of-bob", "mine", "bob", "", ""),
        document("mine-in-team", "mine", "alice", "ts", ""),
        document("team", "", "alice", "ts", "shared"),
        document("team-of-bob", "team", "bob", "ts", ""),
        document("team-private", "team", "alice", "", ""),
        document("team-elsewhere", "team", "alice", "", "private"),
        // In a folder of another scope, from before places were checked.
        document("stray", "", "bob", "", "private"),
        document("stray-below", "stray", "bob", "", ""),
        document("loose", "", "alice", "", ""),
        document("loose-below", "loose", "alice", "", ""),
    ];
    let rows = format!(
        "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
         VALUES ('ws', 'acme', 'WS', 'alice', now());
         INSERT INTO teamspaces (id, workspace_id, tenant_id, name, icon, created_by, created_at)
         VALUES ('ts', 'ws', 'acme', 'Team', 'T', 'alice', now());
         INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, created_at,
             teamspace_id)
         VALUES ('private', 'ws', 'acme', 'P', 'alice', now(), NULL),
                ('shared', 'ws', 'acme', 'S', 'alice', now(), 'ts');
         {}",
        documents.concat()
    );
    run_sql(&db.url, rows).await;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../db/migrations");
    let migration = fs::read_to_string(directory.join("0025_item_owners.sql")).unwrap();
    run_sql(&db.url, migration).await;
    // As a version from before the migration does it.
    run_sql(&db.url, document("later", "", "bob", "", "")).await;

    let database = Database::connect(&db.url).await.unwrap();
    let documents = PostgresDocuments(database.clone());
    let stored = async |id: &str| {
        let document = documents.get(&"acme".into(), &id.into()).await.unwrap();
        document.unwrap()
    };
    for (id, owner, folder) in [
        ("mine", "alice", Some("private")),
        ("mine-below", "alice", Some("private")),
        ("mine-deep", "alice", Some("private")),
        ("mine-of-bob", "bob", None),
        ("mine-in-team", "alice", None),
        ("team", "alice", Some("shared")),
        ("team-of-bob", "bob", Some("shared")),
        ("team-private", "alice", None),
        ("team-elsewhere", "alice", Some("private")),
        ("stray", "bob", Some("private")),
        ("stray-below", "bob", None),
        ("loose", "alice", None),
        ("loose-below", "alice", None),
        ("later", "bob", None),
    ] {
        let document = stored(id).await;
        let folder = folder.map(FolderId::from);
        assert_eq!(document.owner_id, owner.into(), "{id}");
        assert_eq!(document.folder_id, folder, "{id}");
    }
    let folders = PostgresFolders(database.clone());
    let folder = folders.get(&"acme".into(), &"private".into()).await;
    assert_eq!(folder.unwrap().unwrap().owner_id, "alice".into());
    database.close().await;
}
