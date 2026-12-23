//! Teamspace aggregate (teamspaces spec): a member-scoped group of documents in
//! one workspace. Membership adds to any workspace role.

use crate::error::DomainResult;
use crate::ids::{TeamspaceId, TenantId, UserId, WorkspaceId};
use crate::memberships::Role;
use crate::text::valid_name;
use chrono::{DateTime, Utc};

pub const MAX_NAME_LENGTH: usize = 120;
const DEFAULT_ICON: &str = "T";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Teamspace {
    pub id: TeamspaceId,
    pub workspace_id: WorkspaceId,
    pub tenant_id: TenantId,
    pub name: String,
    pub icon: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
}

impl Teamspace {
    /// Validates a new teamspace and fills in the default icon.
    pub fn create(mut self) -> DomainResult<Self> {
        self.name = valid_name("teamspace", &self.name, MAX_NAME_LENGTH)?;
        if self.icon.is_empty() {
            DEFAULT_ICON.clone_into(&mut self.icon);
        }
        Ok(self)
    }

    pub fn rename(mut self, name: &str) -> DomainResult<Self> {
        self.name = valid_name("teamspace", name, MAX_NAME_LENGTH)?;
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamspaceMembership {
    pub teamspace_id: TeamspaceId,
    pub user_id: UserId,
    pub role: Role,
    pub granted_at: DateTime<Utc>,
}
