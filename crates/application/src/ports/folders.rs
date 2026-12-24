use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, WorkspaceId};
use cyberarche_domain::placement::FolderMove;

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
    /// Stores a new name. Only `relocate` moves a folder.
    async fn update(&self, folder: &Folder) -> AppResult<()>;
    /// Moves a folder with the folders and documents inside it, all or nothing and
    /// one move at a time in a workspace. Fails with `ValidationFailed` for a place
    /// inside the folder or too deep, and with `Conflict` when either end changed
    /// since the move was authorized.
    async fn relocate(&self, relocation: &FolderMove) -> AppResult<Folder>;
    /// Removes the folder and its sub-folders. Documents are detached, not deleted.
    async fn delete(&self, tenant: &TenantId, id: &FolderId) -> AppResult<()>;
}
