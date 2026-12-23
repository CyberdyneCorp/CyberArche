//! Roles and memberships (permissions-sharing spec).

use crate::ids::{DocumentId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Ordered from least to most capable, so roles can be compared directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Commenter,
    Editor,
    Owner,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Commenter => "commenter",
            Self::Editor => "editor",
            Self::Owner => "owner",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Viewer, Self::Commenter, Self::Editor, Self::Owner]
            .into_iter()
            .find(|role| role.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMembership {
    pub workspace_id: WorkspaceId,
    pub user_id: UserId,
    pub role: Role,
    pub granted_at: DateTime<Utc>,
}

/// Document-level override of the inherited role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentGrant {
    pub document_id: DocumentId,
    pub user_id: UserId,
    pub role: Role,
    pub granted_at: DateTime<Utc>,
}

/// A document grant overrides everything and may deliberately demote. Otherwise
/// the strongest inherited role applies.
pub fn effective_role(
    workspace: Option<Role>,
    grant: Option<Role>,
    teamspace: Option<Role>,
) -> Option<Role> {
    grant.or(workspace.max(teamspace))
}
