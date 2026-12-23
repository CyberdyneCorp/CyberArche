//! Workspace aggregate (document-model spec). A workspace belongs to exactly one
//! tenant, taken from verified token claims and never from request input.

use crate::error::DomainResult;
use crate::ids::{TenantId, UserId, WorkspaceId};
use crate::text::valid_name;
use chrono::{DateTime, Utc};

pub const MAX_NAME_LENGTH: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub tenant_id: TenantId,
    pub name: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    /// The isolated CyberdyneRAG project behind this workspace, once provisioned.
    pub rag_project_slug: Option<String>,
}

impl Workspace {
    pub fn create(
        id: WorkspaceId,
        tenant_id: TenantId,
        name: &str,
        created_by: UserId,
        created_at: DateTime<Utc>,
    ) -> DomainResult<Self> {
        let name = valid_name("workspace", name, MAX_NAME_LENGTH)?;
        Ok(Self {
            id,
            tenant_id,
            name,
            created_by,
            created_at,
            rag_project_slug: None,
        })
    }

    pub fn rename(mut self, name: &str) -> DomainResult<Self> {
        self.name = valid_name("workspace", name, MAX_NAME_LENGTH)?;
        Ok(self)
    }

    pub fn with_rag_project(mut self, slug: &str) -> Self {
        self.rag_project_slug = Some(slug.to_owned());
        self
    }
}
