use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::folders::{Folder, GrantedFolder};
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::FolderGrant;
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
    /// Removes the folder, its sub-folders and their grants. Documents are detached,
    /// not deleted.
    async fn delete(&self, tenant: &TenantId, id: &FolderId) -> AppResult<()>;
    /// These folders and all that contain them, each once and in any order, with the
    /// grants of the user. One query however many there are.
    async fn with_above(
        &self,
        tenant: &TenantId,
        folders: &[FolderId],
        user: &UserId,
    ) -> AppResult<Vec<GrantedFolder>>;
    /// Gives a role or replaces it.
    async fn add_grant(&self, grant: &FolderGrant) -> AppResult<()>;
    async fn grant(&self, folder: &FolderId, user: &UserId) -> AppResult<Option<FolderGrant>>;
    /// The grants on all of `folders`, oldest first.
    async fn list_grants(&self, folders: &[FolderId]) -> AppResult<Vec<FolderGrant>>;
    /// Newest first.
    async fn grants_for_user(&self, user: &UserId) -> AppResult<Vec<FolderGrant>>;
    /// Returns whether there was a grant.
    async fn remove_grant(&self, folder: &FolderId, user: &UserId) -> AppResult<bool>;
}
