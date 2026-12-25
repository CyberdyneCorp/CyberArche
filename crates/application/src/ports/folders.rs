use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::folders::{Folder, GrantedFolder};
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::FolderGrant;
use cyberarche_domain::placement::FolderMove;

#[async_trait]
pub trait FolderRepository: Send + Sync {
    /// Stores a folder as it is.
    async fn add(&self, folder: &Folder) -> AppResult<()>;
    /// Adds a new folder. Fails with `Conflict` when its parent was moved or deleted
    /// since it was authorized, and with `ValidationFailed` when it would be too deep.
    /// Keeps moves out meanwhile.
    async fn create(&self, folder: &Folder) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &FolderId) -> AppResult<Option<Folder>>;
    /// Ignores the tenant. Only for keeping relationships in step with the rows.
    async fn get_any_tenant(&self, id: &FolderId) -> AppResult<Option<Folder>>;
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
    /// `delete` that also moves the documents inside to the trash, all or nothing.
    /// Fails with `Conflict` when the folder was moved since this was authorized.
    async fn delete_with_documents(&self, folder: &Folder, at: DateTime<Utc>) -> AppResult<()>;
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
