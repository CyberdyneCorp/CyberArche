use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::ids::{TemplateId, TenantId, WorkspaceId};
use cyberarche_domain::templates::Template;

#[async_trait]
pub trait TemplateRepository: Send + Sync {
    async fn add(&self, template: &Template) -> AppResult<()>;
    /// Newest first.
    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Template>>;
    async fn get(&self, tenant: &TenantId, id: &TemplateId) -> AppResult<Option<Template>>;
    async fn delete(&self, tenant: &TenantId, id: &TemplateId) -> AppResult<()>;
}
