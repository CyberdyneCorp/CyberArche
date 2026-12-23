use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::collections::Collection;
use cyberarche_domain::ids::{CollectionId, DocumentId, TenantId, WorkspaceId};

/// Lists are ordered by creation time.
#[async_trait]
pub trait CollectionRepository: Send + Sync {
    async fn add(&self, collection: &Collection) -> AppResult<()>;
    async fn get(&self, tenant: &TenantId, id: &CollectionId) -> AppResult<Option<Collection>>;
    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Collection>>;
    /// Every collection of every tenant, for the reminder sweep.
    async fn list_all(&self) -> AppResult<Vec<Collection>>;
    /// Replaces the name, schema and views.
    async fn update(&self, collection: &Collection) -> AppResult<()>;
    async fn delete(&self, tenant: &TenantId, id: &CollectionId) -> AppResult<()>;
}

/// The last date value a reminder was sent for, per row and property. A new
/// value replaces the old one, which arms the reminder again.
#[async_trait]
pub trait ReminderStateRepository: Send + Sync {
    async fn was_reminded(
        &self,
        document: &DocumentId,
        property: &str,
        value: &str,
    ) -> AppResult<bool>;
    async fn mark_reminded(
        &self,
        document: &DocumentId,
        property: &str,
        value: &str,
    ) -> AppResult<()>;
}
