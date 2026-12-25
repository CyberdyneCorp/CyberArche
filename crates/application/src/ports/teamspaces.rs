use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::ids::{DocumentId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};

#[async_trait]
pub trait TeamspaceRepository: Send + Sync {
    async fn add(&self, teamspace: &Teamspace) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &TeamspaceId) -> AppResult<Option<Teamspace>>;
    /// Ignores the tenant. Only for keeping relationships in step with the rows.
    async fn get_any_tenant(&self, id: &TeamspaceId) -> AppResult<Option<Teamspace>>;
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Teamspace>>;
    async fn add_member(&self, membership: &TeamspaceMembership) -> AppResult<()>;
    async fn remove_member(&self, teamspace: &TeamspaceId, user: &UserId) -> AppResult<()>;
    async fn member_role(
        &self,
        teamspace: &TeamspaceId,
        user: &UserId,
    ) -> AppResult<Option<TeamspaceMembership>>;
    /// The user's memberships among `teamspaces`, in any order.
    async fn member_roles(
        &self,
        teamspaces: &[TeamspaceId],
        user: &UserId,
    ) -> AppResult<Vec<TeamspaceMembership>>;
    async fn members(&self, teamspace: &TeamspaceId) -> AppResult<Vec<TeamspaceMembership>>;
    async fn teamspaces_for_user(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<Vec<Teamspace>>;
    /// Removes the teamspace and its memberships. The use case handles its
    /// documents and folders.
    async fn delete(&self, tenant: &TenantId, id: &TeamspaceId) -> AppResult<()>;
}

#[async_trait]
pub trait FavoriteRepository: Send + Sync {
    async fn add(&self, user: &UserId, document: &DocumentId) -> AppResult<()>;
    async fn remove(&self, user: &UserId, document: &DocumentId) -> AppResult<()>;
    async fn list_for_user(&self, user: &UserId) -> AppResult<Vec<DocumentId>>;
    async fn is_favorite(&self, user: &UserId, document: &DocumentId) -> AppResult<bool>;
}
