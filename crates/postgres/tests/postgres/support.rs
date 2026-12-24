pub use crate::empty_database::{EmptyDatabase, run_sql};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::repositories::{DocumentRepository, WorkspaceRepository};
use cyberarche_application::ports::teamspaces::TeamspaceRepository;
use cyberarche_domain::collections::Collection;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{TenantId, UserId, WorkspaceId};
use cyberarche_domain::teamspaces::Teamspace;
use cyberarche_domain::workspaces::Workspace;
use cyberarche_postgres::{
    Database, PostgresDocuments, PostgresFolders, PostgresTeamspaces, PostgresWorkspaces, migrate,
};
use serde_json::Map;
use sqlx::postgres::PgRow;
use sqlx::{Connection, PgConnection, Row};
use std::ops::Deref;

pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()
}

pub fn minutes_later(minutes: i64) -> DateTime<Utc> {
    now() + TimeDelta::minutes(minutes)
}

pub fn acme() -> TenantId {
    "acme".into()
}

pub fn globex() -> TenantId {
    "globex".into()
}

pub fn alice() -> UserId {
    "alice".into()
}

pub fn bob() -> UserId {
    "bob".into()
}

pub fn carol() -> UserId {
    "carol".into()
}

pub fn ws_1() -> WorkspaceId {
    "ws-1".into()
}

/// A migrated database that dereferences to its pool.
pub struct TestDatabase {
    pool: Database,
    empty: EmptyDatabase,
}

impl Deref for TestDatabase {
    type Target = Database;

    fn deref(&self) -> &Database {
        &self.pool
    }
}

impl TestDatabase {
    pub async fn create() -> Option<Self> {
        let empty = EmptyDatabase::create().await?;
        migrate(&empty.url).await.unwrap();
        let pool = Database::connect(&empty.url).await.unwrap();
        Some(Self { pool, empty })
    }

    /// With the workspace "ws-1" and the documents "d-1" and "d-2".
    pub async fn seeded() -> Option<Self> {
        let database = Self::create().await?;
        let workspaces = PostgresWorkspaces(database.clone());
        workspaces.add(&workspace("ws-1")).await.unwrap();
        for id in ["d-1", "d-2"] {
            database.add_document(&document(id)).await;
        }
        Some(database)
    }

    pub async fn add_document(&self, document: &Document) {
        let documents = PostgresDocuments(self.pool.clone());
        documents.add(document).await.unwrap();
    }

    /// The teamspace "ts-1", the folder "f-1" and the document "p-1".
    pub async fn add_places(&self) {
        let teamspaces = PostgresTeamspaces(self.pool.clone());
        teamspaces.add(&teamspace("ts-1")).await.unwrap();
        PostgresFolders(self.pool.clone())
            .add(&folder("f-1", "Box"))
            .await
            .unwrap();
        self.add_document(&document("p-1")).await;
    }

    pub async fn sql(&self, sql: &str) {
        run_sql(&self.empty.url, sql.to_owned()).await;
    }

    /// The single text value that a query returns.
    pub async fn text(&self, sql: &'static str) -> String {
        let mut connection = PgConnection::connect(&self.empty.url).await.unwrap();
        let value = sqlx::query_scalar(sql).fetch_one(&mut connection).await;
        connection.close().await.unwrap();
        value.unwrap()
    }

    /// The rows of a script of several statements, each value as text.
    pub async fn report(&self, sql: &'static str) -> Vec<Vec<String>> {
        let mut connection = PgConnection::connect(&self.empty.url).await.unwrap();
        let rows = sqlx::raw_sql(sql).fetch_all(&mut connection).await;
        connection.close().await.unwrap();
        let text = |row: &PgRow, at| row.try_get_unchecked::<Option<String>, _>(at);
        let texts = |row: PgRow| {
            let values = (0..row.len()).map(|at| text(&row, at).unwrap().unwrap_or_default());
            values.collect()
        };
        rows.unwrap().into_iter().map(texts).collect()
    }
}

pub fn workspace(id: &str) -> Workspace {
    Workspace {
        id: id.into(),
        tenant_id: acme(),
        name: "WS".into(),
        created_by: alice(),
        created_at: now(),
        rag_project_slug: Some("slug-1".into()),
    }
}

pub fn document(id: &str) -> Document {
    Document {
        id: id.into(),
        workspace_id: ws_1(),
        tenant_id: acme(),
        title: "Doc".into(),
        parent_id: None,
        position: 0,
        created_by: alice(),
        created_at: now(),
        updated_at: now(),
        trashed: false,
        trashed_from_parent_id: None,
        teamspace_id: None,
        folder_id: None,
        owner_id: alice(),
        collection_id: None,
        properties: Map::new(),
    }
}

pub fn teamspace(id: &str) -> Teamspace {
    Teamspace {
        id: id.into(),
        workspace_id: ws_1(),
        tenant_id: acme(),
        name: "Tessera".into(),
        icon: "T".into(),
        created_by: alice(),
        created_at: now(),
    }
}

pub fn folder(id: &str, name: &str) -> Folder {
    Folder {
        id: id.into(),
        workspace_id: ws_1(),
        tenant_id: acme(),
        name: name.into(),
        created_by: alice(),
        created_at: now(),
        teamspace_id: None,
        parent_folder_id: None,
        owner_id: alice(),
    }
}

pub fn collection(id: &str, name: &str) -> Collection {
    Collection {
        id: id.into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        name: name.into(),
        properties: Vec::new(),
        views: Vec::new(),
        created_at: now(),
    }
}
