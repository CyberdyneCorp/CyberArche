use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, WorkspaceId};

#[async_trait]
pub trait FolderRepository: Send + Sync {
    async fn add(&self, folder: &Folder) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &FolderId) -> AppResult<Option<Folder>>;
    /// Every folder of the workspace; the use case decides what is visible.
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Folder>>;
    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Folder>>;
    async fn update(&self, folder: &Folder) -> AppResult<()>;
    /// Removes the folder and its sub-folders. Documents are detached, not deleted.
    async fn delete(&self, tenant: &TenantId, id: &FolderId) -> AppResult<()>;
}
