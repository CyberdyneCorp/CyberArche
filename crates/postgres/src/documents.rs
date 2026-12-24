use crate::PostgresDocuments;
use crate::database::{Columns, Record, Statement, commit, execute_in, limit, texts};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{
    CollectionId, DocumentId, FolderId, TeamspaceId, TenantId, WorkspaceId,
};
use sqlx::types::Json;
use sqlx::{query, query_scalar};

impl Record for Document {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            workspace_id: row.id("workspace_id")?,
            tenant_id: row.id("tenant_id")?,
            title: row.get("title")?,
            parent_id: row.optional_id("parent_id")?,
            position: row.get("position")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
            trashed: row.get("trashed")?,
            trashed_from_parent_id: row.optional_id("trashed_from_parent_id")?,
            teamspace_id: row.optional_id("teamspace_id")?,
            folder_id: row.optional_id("folder_id")?,
            collection_id: row.optional_id("collection_id")?,
            properties: row.json("properties")?,
        })
    }
}

/// Writes the columns that can change.
fn update_statement(document: &Document) -> Statement<'_> {
    query(
        "UPDATE documents SET
             title = $2, parent_id = $3, position = $4, updated_at = $5,
             trashed = $6, trashed_from_parent_id = $7, teamspace_id = $8,
             folder_id = $9, collection_id = $10, properties = $11
         WHERE id = $1",
    )
    .bind(document.id.as_str())
    .bind(&document.title)
    .bind(document.parent_id.as_ref().map(DocumentId::as_str))
    .bind(document.position)
    .bind(document.updated_at)
    .bind(document.trashed)
    .bind(
        document
            .trashed_from_parent_id
            .as_ref()
            .map(DocumentId::as_str),
    )
    .bind(document.teamspace_id.as_ref().map(TeamspaceId::as_str))
    .bind(document.folder_id.as_ref().map(FolderId::as_str))
    .bind(document.collection_id.as_ref().map(CollectionId::as_str))
    .bind(Json(&document.properties))
}

#[async_trait]
impl DocumentRepository for PostgresDocuments {
    async fn add(&self, document: &Document) -> AppResult<()> {
        let insert = query(
            "INSERT INTO documents
                 (id, workspace_id, tenant_id, title, parent_id, position,
                  created_by, created_at, updated_at, trashed,
                  trashed_from_parent_id, teamspace_id, folder_id,
                  collection_id, properties)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(document.id.as_str())
        .bind(document.workspace_id.as_str())
        .bind(document.tenant_id.as_str())
        .bind(&document.title)
        .bind(document.parent_id.as_ref().map(DocumentId::as_str))
        .bind(document.position)
        .bind(document.created_by.as_str())
        .bind(document.created_at)
        .bind(document.updated_at)
        .bind(document.trashed)
        .bind(
            document
                .trashed_from_parent_id
                .as_ref()
                .map(DocumentId::as_str),
        )
        .bind(document.teamspace_id.as_ref().map(TeamspaceId::as_str))
        .bind(document.folder_id.as_ref().map(FolderId::as_str))
        .bind(document.collection_id.as_ref().map(CollectionId::as_str))
        .bind(Json(&document.properties));
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &DocumentId) -> AppResult<Option<Document>> {
        let select = query("SELECT * FROM documents WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn get_many(&self, tenant: &TenantId, ids: &[DocumentId]) -> AppResult<Vec<Document>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let select = query("SELECT * FROM documents WHERE id = ANY($1) AND tenant_id = $2");
        let select = select.bind(texts(ids)).bind(tenant.as_str());
        self.0.all(select).await
    }

    async fn get_any_tenant(&self, id: &DocumentId) -> AppResult<Option<Document>> {
        let select = query("SELECT * FROM documents WHERE id = $1");
        self.0.first(select.bind(id.as_str())).await
    }

    async fn get_many_any_tenant(&self, ids: &[DocumentId]) -> AppResult<Vec<Document>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let select = query("SELECT * FROM documents WHERE id = ANY($1)");
        self.0.all(select.bind(texts(ids))).await
    }

    async fn children(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        parent: Option<&DocumentId>,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND workspace_id = $2
               AND parent_id IS NOT DISTINCT FROM $3 AND trashed = FALSE
             ORDER BY position",
        )
        .bind(tenant.as_str())
        .bind(workspace.as_str())
        .bind(parent.map(DocumentId::as_str));
        self.0.all(select).await
    }

    async fn list_trashed(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND workspace_id = $2 AND trashed = TRUE
             ORDER BY updated_at DESC",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND workspace_id = $2 AND trashed = FALSE
             ORDER BY lower(title)",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND teamspace_id = $2 AND trashed = FALSE
             ORDER BY position",
        );
        let select = select.bind(tenant.as_str()).bind(teamspace.as_str());
        self.0.all(select).await
    }

    async fn list_for_folder(
        &self,
        tenant: &TenantId,
        folder: &FolderId,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND folder_id = $2 AND trashed = FALSE
             ORDER BY position",
        );
        self.0
            .all(select.bind(tenant.as_str()).bind(folder.as_str()))
            .await
    }

    async fn list_by_collection(
        &self,
        tenant: &TenantId,
        collection: &CollectionId,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND collection_id = $2 AND trashed = FALSE
             ORDER BY position",
        );
        let select = select.bind(tenant.as_str()).bind(collection.as_str());
        self.0.all(select).await
    }

    async fn update(&self, document: &Document) -> AppResult<()> {
        self.0.execute(update_statement(document)).await?;
        Ok(())
    }

    async fn update_many(&self, documents: &[Document]) -> AppResult<()> {
        let mut transaction = self.0.begin().await?;
        for document in documents {
            execute_in(&mut transaction, update_statement(document)).await?;
        }
        commit(transaction).await
    }

    async fn search_by_title(
        &self,
        tenant: &TenantId,
        text: &str,
        offset: usize,
        count: usize,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND trashed = FALSE
               AND title ILIKE '%' || $2::text || '%'
             ORDER BY title, id
             LIMIT $3 OFFSET $4",
        )
        .bind(tenant.as_str())
        .bind(text)
        .bind(limit(count))
        .bind(limit(offset));
        self.0.all(select).await
    }

    async fn purge(&self, tenant: &TenantId, id: &DocumentId) -> AppResult<Vec<DocumentId>> {
        // Deleting the root cascades to its children and to all rows they own, so
        // the subtree is only collected to report it.
        let mut transaction = self.0.begin().await?;
        let subtree = query_scalar(
            "WITH RECURSIVE subtree(id) AS (
                 SELECT id FROM documents WHERE id = $1 AND tenant_id = $2
                 UNION ALL
                 SELECT d.id FROM documents d JOIN subtree s ON d.parent_id = s.id
             )
             SELECT id FROM subtree",
        )
        .bind(id.as_str())
        .bind(tenant.as_str());
        let purged = subtree.fetch_all(&mut *transaction).await;
        let purged: Vec<String> = purged.map_err(anyhow::Error::from)?;
        let delete = query("DELETE FROM documents WHERE id = $1 AND tenant_id = $2");
        let delete = delete.bind(id.as_str()).bind(tenant.as_str());
        execute_in(&mut transaction, delete).await?;
        commit(transaction).await?;
        Ok(purged.into_iter().map(DocumentId::from).collect())
    }
}
