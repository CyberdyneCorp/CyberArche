//! A document repository that cannot list the rows of one collection.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::memory::MemoryDocuments;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{
    CollectionId, DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId,
};
use cyberarche_domain::placement::DocumentMove;
use cyberarche_domain::teamspaces::Teamspace;

pub struct BrokenDocuments {
    pub stored: MemoryDocuments,
    pub broken: CollectionId,
}

#[async_trait]
impl DocumentRepository for BrokenDocuments {
    async fn add(&self, document: &Document) -> AppResult<()> {
        self.stored.add(document).await
    }

    async fn create(&self, document: &Document) -> AppResult<()> {
        self.stored.create(document).await
    }

    async fn get(&self, tenant: &TenantId, id: &DocumentId) -> AppResult<Option<Document>> {
        self.stored.get(tenant, id).await
    }

    async fn get_many(&self, tenant: &TenantId, ids: &[DocumentId]) -> AppResult<Vec<Document>> {
        self.stored.get_many(tenant, ids).await
    }

    async fn get_any_tenant(&self, id: &DocumentId) -> AppResult<Option<Document>> {
        self.stored.get_any_tenant(id).await
    }

    async fn get_many_any_tenant(&self, ids: &[DocumentId]) -> AppResult<Vec<Document>> {
        self.stored.get_many_any_tenant(ids).await
    }

    async fn children(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        parent: Option<&DocumentId>,
    ) -> AppResult<Vec<Document>> {
        self.stored.children(tenant, workspace, parent).await
    }

    async fn list_trashed(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        self.stored.list_trashed(tenant, workspace).await
    }

    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        self.stored.list_in_workspace(tenant, workspace).await
    }

    async fn list_private(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        owner: &UserId,
    ) -> AppResult<Vec<Document>> {
        self.stored.list_private(tenant, workspace, owner).await
    }

    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Document>> {
        self.stored.list_for_teamspace(tenant, teamspace).await
    }

    async fn list_for_folder(
        &self,
        tenant: &TenantId,
        folder: &FolderId,
    ) -> AppResult<Vec<Document>> {
        self.stored.list_for_folder(tenant, folder).await
    }

    async fn list_by_collection(
        &self,
        tenant: &TenantId,
        collection: &CollectionId,
    ) -> AppResult<Vec<Document>> {
        if *collection == self.broken {
            return Err(anyhow::anyhow!("db down").into());
        }
        self.stored.list_by_collection(tenant, collection).await
    }

    async fn update(&self, document: &Document) -> AppResult<()> {
        self.stored.update(document).await
    }

    async fn set_trashed(
        &self,
        document: &Document,
        trashed: bool,
        at: DateTime<Utc>,
    ) -> AppResult<Document> {
        self.stored.set_trashed(document, trashed, at).await
    }

    async fn trash_teamspace(&self, teamspace: &Teamspace, at: DateTime<Utc>) -> AppResult<()> {
        self.stored.trash_teamspace(teamspace, at).await
    }

    async fn relocate(&self, relocation: &DocumentMove) -> AppResult<Document> {
        self.stored.relocate(relocation).await
    }

    async fn set_positions(
        &self,
        positions: &[(DocumentId, i32)],
        updated_at: DateTime<Utc>,
    ) -> AppResult<()> {
        self.stored.set_positions(positions, updated_at).await
    }

    async fn search_by_title(
        &self,
        tenant: &TenantId,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> AppResult<Vec<Document>> {
        self.stored
            .search_by_title(tenant, query, offset, limit)
            .await
    }

    async fn purge(&self, document: &Document) -> AppResult<Vec<DocumentId>> {
        self.stored.purge(document).await
    }
}
