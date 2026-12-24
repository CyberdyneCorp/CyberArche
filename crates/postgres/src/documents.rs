use crate::PostgresDocuments;
use crate::database::{
    Columns, Record, Statement, all_in, commit, execute_in, limit, lock_moves, texts,
};
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{
    CollectionId, DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId,
};
use cyberarche_domain::placement::{DocumentMove, check_new_document, purged_with, unmoved};
use cyberarche_domain::teamspaces::Teamspace;
use sqlx::types::Json;
use sqlx::{Postgres, Transaction, query};

impl Record for Document {
    fn read(row: &Columns) -> AppResult<Self> {
        let created_by: UserId = row.id("created_by")?;
        Ok(Self {
            // Versions before migration 0025 store no owner.
            owner_id: row
                .optional_id("owner_id")?
                .unwrap_or_else(|| created_by.clone()),
            created_by,
            id: row.id("id")?,
            workspace_id: row.id("workspace_id")?,
            tenant_id: row.id("tenant_id")?,
            title: row.get("title")?,
            parent_id: row.optional_id("parent_id")?,
            position: row.get("position")?,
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

fn insert(document: &Document) -> Statement<'_> {
    query(
        "INSERT INTO documents
             (id, workspace_id, tenant_id, title, parent_id, position,
              created_by, created_at, updated_at, trashed,
              trashed_from_parent_id, teamspace_id, folder_id,
              collection_id, properties, owner_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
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
    .bind(Json(&document.properties))
    .bind(document.owner_id.as_str())
}

/// A document and all below it. UNION drops what was found before, so a cycle ends too.
async fn subtree(
    transaction: &mut Transaction<'static, Postgres>,
    id: &DocumentId,
) -> AppResult<Vec<Document>> {
    let select = query(
        "WITH RECURSIVE below(id) AS (
             SELECT $1::text
             UNION
             SELECT d.id FROM documents d JOIN below b ON d.parent_id = b.id
         )
         SELECT d.* FROM documents d JOIN below b USING (id)",
    );
    all_in(transaction, select.bind(id.as_str())).await
}

async fn stored(
    transaction: &mut Transaction<'static, Postgres>,
    id: Option<&DocumentId>,
) -> AppResult<Option<Document>> {
    let select = query("SELECT * FROM documents WHERE id = $1");
    let found = all_in(transaction, select.bind(id.map(DocumentId::as_str))).await?;
    Ok(found.into_iter().next())
}

async fn stored_folder(
    transaction: &mut Transaction<'static, Postgres>,
    id: Option<&FolderId>,
) -> AppResult<Option<Folder>> {
    let select = query("SELECT * FROM folders WHERE id = $1");
    let found = all_in(transaction, select.bind(id.map(FolderId::as_str))).await?;
    Ok(found.into_iter().next())
}

#[async_trait]
impl DocumentRepository for PostgresDocuments {
    async fn add(&self, document: &Document) -> AppResult<()> {
        self.0.execute(insert(document)).await?;
        Ok(())
    }

    async fn create(&self, document: &Document) -> AppResult<()> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &document.workspace_id).await?;
        let parent = stored(&mut transaction, document.parent_id.as_ref()).await?;
        let folder = stored_folder(&mut transaction, document.folder_id.as_ref()).await?;
        check_new_document(document, parent.as_ref(), folder.as_ref())?;
        execute_in(&mut transaction, insert(document)).await?;
        commit(transaction).await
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

    async fn list_private(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        owner: &UserId,
    ) -> AppResult<Vec<Document>> {
        let select = query(
            "SELECT * FROM documents
             WHERE tenant_id = $1 AND workspace_id = $2
               AND COALESCE(owner_id, created_by) = $3
               AND teamspace_id IS NULL AND folder_id IS NULL AND trashed = FALSE
             ORDER BY position",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select.bind(owner.as_str())).await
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
        let update = query(
            "UPDATE documents SET
                 title = $2, collection_id = $3, properties = $4, updated_at = $5
             WHERE id = $1",
        )
        .bind(document.id.as_str())
        .bind(&document.title)
        .bind(document.collection_id.as_ref().map(CollectionId::as_str))
        .bind(Json(&document.properties))
        .bind(document.updated_at);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn set_trashed(
        &self,
        document: &Document,
        trashed: bool,
        at: DateTime<Utc>,
    ) -> AppResult<Document> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &document.workspace_id).await?;
        let now = stored(&mut transaction, Some(&document.id)).await?;
        let changed = unmoved(now, document)?.with_trashed(trashed, at);
        let former_parent = changed.trashed_from_parent_id.as_ref();
        let update = query(
            "UPDATE documents SET trashed = $2, parent_id = $3,
                 trashed_from_parent_id = $4, updated_at = $5
             WHERE id = $1",
        )
        .bind(changed.id.as_str())
        .bind(changed.trashed)
        .bind(changed.parent_id.as_ref().map(DocumentId::as_str))
        .bind(former_parent.map(DocumentId::as_str))
        .bind(changed.updated_at);
        execute_in(&mut transaction, update).await?;
        commit(transaction).await?;
        Ok(changed)
    }

    async fn trash_teamspace(&self, teamspace: &Teamspace, at: DateTime<Utc>) -> AppResult<()> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &teamspace.workspace_id).await?;
        let update = query(
            "UPDATE documents SET trashed = TRUE, trashed_from_parent_id = parent_id,
                 teamspace_id = NULL, folder_id = NULL, updated_at = $2
             WHERE teamspace_id = $1 AND trashed = FALSE",
        );
        let update = update.bind(teamspace.id.as_str()).bind(at);
        execute_in(&mut transaction, update).await?;
        commit(transaction).await
    }

    async fn relocate(&self, relocation: &DocumentMove) -> AppResult<Document> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &relocation.document.workspace_id).await?;
        let id = &relocation.document.id;
        let below = subtree(&mut transaction, id).await?;
        let parent = stored(&mut transaction, relocation.parent_id.as_ref()).await?;
        let folder = stored_folder(&mut transaction, relocation.to.folder_id.as_ref()).await?;
        relocation.check_folder(folder.as_ref())?;
        let moved = relocation.apply(below, parent.as_ref())?;

        let ids: Vec<_> = moved.iter().map(|document| &document.id).collect();
        let place = query(
            "UPDATE documents SET teamspace_id = $2, folder_id = $3,
                 owner_id = COALESCE($4, owner_id)
             WHERE id = ANY($1)",
        )
        .bind(texts(&ids))
        .bind(relocation.to.scope.teamspace().map(TeamspaceId::as_str))
        .bind(relocation.to.folder_id.as_ref().map(FolderId::as_str))
        .bind(relocation.to.scope.owner().map(UserId::as_str));
        execute_in(&mut transaction, place).await?;
        let reparent = query(
            "UPDATE documents SET parent_id = $2, position = $3, updated_at = $4
             WHERE id = $1",
        )
        .bind(id.as_str())
        .bind(relocation.parent_id.as_ref().map(DocumentId::as_str))
        .bind(relocation.position)
        .bind(relocation.at);
        execute_in(&mut transaction, reparent).await?;
        commit(transaction).await?;
        Ok(moved.into_iter().next().context("no moved document")?)
    }

    async fn set_positions(
        &self,
        positions: &[(DocumentId, i32)],
        updated_at: DateTime<Utc>,
    ) -> AppResult<()> {
        let (ids, positions): (Vec<_>, Vec<_>) = positions
            .iter()
            .map(|(id, position)| (id.as_str(), *position))
            .unzip();
        let update = query(
            "UPDATE documents d SET position = p.position, updated_at = $3
             FROM unnest($1::text[], $2::int[]) AS p (id, position)
             WHERE d.id = p.id",
        );
        self.0
            .execute(update.bind(ids).bind(positions).bind(updated_at))
            .await?;
        Ok(())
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

    async fn purge(&self, document: &Document) -> AppResult<Vec<DocumentId>> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &document.workspace_id).await?;
        let subtree = subtree(&mut transaction, &document.id).await?;
        let purged = purged_with(document, &subtree)?;
        // Deleting a document cascades to those below it, so what stays is detached.
        let detach = query(
            "UPDATE documents SET parent_id = NULL, trashed_from_parent_id = NULL
             WHERE parent_id = ANY($1) AND id <> ALL($1)",
        );
        execute_in(&mut transaction, detach.bind(texts(&purged))).await?;
        let delete = query("DELETE FROM documents WHERE id = ANY($1)");
        execute_in(&mut transaction, delete.bind(texts(&purged))).await?;
        commit(transaction).await?;
        Ok(purged)
    }
}
