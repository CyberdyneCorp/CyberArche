//! Folder aggregate (folders spec). A folder belongs to a teamspace, or is
//! private to its creator. Folders may nest.

use crate::error::DomainResult;
use crate::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use crate::text::valid_name;
use chrono::{DateTime, Utc};

pub const MAX_NAME_LENGTH: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    pub workspace_id: WorkspaceId,
    pub tenant_id: TenantId,
    pub name: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    /// `None` is a private folder, visible only to its creator.
    pub teamspace_id: Option<TeamspaceId>,
    pub parent_folder_id: Option<FolderId>,
}

impl Folder {
    /// Validates the name of a new folder.
    pub fn create(mut self) -> DomainResult<Self> {
        self.name = valid_name("folder", &self.name, MAX_NAME_LENGTH)?;
        Ok(self)
    }

    pub fn is_private(&self) -> bool {
        self.teamspace_id.is_none()
    }

    pub fn rename(mut self, name: &str) -> DomainResult<Self> {
        self.name = valid_name("folder", name, MAX_NAME_LENGTH)?;
        Ok(self)
    }
}
