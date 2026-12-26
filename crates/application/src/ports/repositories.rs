//! Repositories for the document model.

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{
    CollectionId, DocumentId, FolderId, SnapshotId, TeamspaceId, TenantId, UserId, WorkspaceId,
};
use cyberarche_domain::memberships::{DocumentGrant, WorkspaceMembership};
use cyberarche_domain::placement::DocumentMove;
use cyberarche_domain::snapshots::Snapshot;
use cyberarche_domain::teamspaces::Teamspace;
use cyberarche_domain::workspaces::Workspace;

#[async_trait]
pub trait WorkspaceRepository: Send + Sync {
    async fn add(&self, workspace: &Workspace) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &WorkspaceId) -> AppResult<Option<Workspace>>;
    /// Ignores the tenant. Only for comparing relationships with the rows.
    async fn get_any_tenant(&self, id: &WorkspaceId) -> AppResult<Option<Workspace>>;
    async fn list_for_tenant(&self, tenant: &TenantId) -> AppResult<Vec<Workspace>>;
    async fn update(&self, workspace: &Workspace) -> AppResult<()>;
}

/// Lists leave out trashed documents unless stated otherwise.
#[async_trait]
pub trait DocumentRepository: Send + Sync {
    /// Stores a document as it is.
    async fn add(&self, document: &Document) -> AppResult<()>;
    /// Adds a new document, unless its parent or folder was moved, trashed or deleted
    /// since it was authorized, which is a `Conflict`. Keeps moves out meanwhile.
    async fn create(&self, document: &Document) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &DocumentId) -> AppResult<Option<Document>>;
    /// The documents that exist among `ids`, trashed ones included, in any order.
    async fn get_many(&self, tenant: &TenantId, ids: &[DocumentId]) -> AppResult<Vec<Document>>;
    /// Ignores the tenant. Only for share links and grants, which decide access
    /// themselves.
    async fn get_any_tenant(&self, id: &DocumentId) -> AppResult<Option<Document>>;
    /// `get_many` with the same exception as `get_any_tenant`.
    async fn get_many_any_tenant(&self, ids: &[DocumentId]) -> AppResult<Vec<Document>>;
    /// Siblings by position. No parent means the workspace's root documents.
    async fn children(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        parent: Option<&DocumentId>,
    ) -> AppResult<Vec<Document>>;
    async fn list_trashed(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>>;
    /// Every document of the workspace, private ones included, by title.
    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>>;
    /// The user's documents outside any teamspace and folder, by position, also those
    /// below another document.
    async fn list_private(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        owner: &UserId,
    ) -> AppResult<Vec<Document>>;
    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Document>>;
    async fn list_for_folder(
        &self,
        tenant: &TenantId,
        folder: &FolderId,
    ) -> AppResult<Vec<Document>>;
    async fn list_by_collection(
        &self,
        tenant: &TenantId,
        collection: &CollectionId,
    ) -> AppResult<Vec<Document>>;
    /// Stores the title, the collection and the properties. Where the document is and
    /// whether it is in the trash have methods of their own, so that saving a document
    /// that was read earlier does not undo a move.
    async fn update(&self, document: &Document) -> AppResult<()>;
    /// Moves a document to the trash or takes it out again, and returns it. Fails with
    /// `Conflict` when it was moved since this was authorized.
    async fn set_trashed(
        &self,
        document: &Document,
        trashed: bool,
        at: DateTime<Utc>,
    ) -> AppResult<Document>;
    /// Moves the documents of a teamspace to the trash and out of the teamspace.
    async fn trash_teamspace(&self, teamspace: &Teamspace, at: DateTime<Utc>) -> AppResult<()>;
    /// Moves a document, and the documents below it that are in the same container,
    /// all or nothing and one move at a time in a workspace. Fails with
    /// `ValidationFailed` for a parent below the document, and with `Conflict` when
    /// either end changed since the move was authorized.
    async fn relocate(&self, relocation: &DocumentMove) -> AppResult<Document>;
    /// Stores positions among siblings and nothing else of the documents.
    async fn set_positions(
        &self,
        positions: &[(DocumentId, i32)],
        updated_at: DateTime<Utc>,
    ) -> AppResult<()>;
    /// Case-insensitive title match, by title and id, after the first `offset`.
    async fn search_by_title(
        &self,
        tenant: &TenantId,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> AppResult<Vec<Document>>;
    /// Removes a trashed document, those below it in the same container and
    /// everything they own, and returns the removed ids. Documents below in another
    /// container stay, without that parent. Agent runs lose their reference but are
    /// kept for audit. Fails with `Conflict` when the document was moved or restored
    /// since this was authorized.
    async fn purge(&self, document: &Document) -> AppResult<Vec<DocumentId>>;
}

#[async_trait]
pub trait SnapshotRepository: Send + Sync {
    async fn add(&self, snapshot: &Snapshot) -> AppResult<()>;
    async fn get(&self, document: &DocumentId, id: &SnapshotId) -> AppResult<Option<Snapshot>>;
    /// Oldest first.
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Snapshot>>;
    async fn latest(&self, document: &DocumentId) -> AppResult<Option<Snapshot>>;
    /// Fails with `NotFound` when the snapshot does not exist.
    async fn set_label(
        &self,
        document: &DocumentId,
        id: &SnapshotId,
        label: Option<&str>,
    ) -> AppResult<Snapshot>;
}

#[async_trait]
pub trait MembershipRepository: Send + Sync {
    /// Adds a member or replaces their role.
    async fn add_workspace_member(&self, membership: &WorkspaceMembership) -> AppResult<()>;
    async fn workspace_role(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<Option<WorkspaceMembership>>;
    /// The user's memberships among `workspaces`, in any order.
    async fn workspace_roles(
        &self,
        workspaces: &[WorkspaceId],
        user: &UserId,
    ) -> AppResult<Vec<WorkspaceMembership>>;
    /// Oldest grant first.
    async fn list_workspace_members(
        &self,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<WorkspaceMembership>>;
    async fn remove_workspace_member(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<()>;
    async fn add_document_grant(&self, grant: &DocumentGrant) -> AppResult<()>;
    async fn document_grant(
        &self,
        document: &DocumentId,
        user: &UserId,
    ) -> AppResult<Option<DocumentGrant>>;
    /// The user's grants on `documents`, in any order.
    async fn document_grants(
        &self,
        documents: &[DocumentId],
        user: &UserId,
    ) -> AppResult<Vec<DocumentGrant>>;
    /// Oldest first.
    async fn list_document_grants(&self, document: &DocumentId) -> AppResult<Vec<DocumentGrant>>;
    /// Returns whether there was a grant.
    async fn remove_document_grant(&self, document: &DocumentId, user: &UserId) -> AppResult<bool>;
    /// Newest first.
    async fn document_grants_for_user(&self, user: &UserId) -> AppResult<Vec<DocumentGrant>>;
}
