//! Roles and memberships (permissions-sharing spec).

use crate::ids::{DocumentId, FolderId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Ordered from least to most capable, so roles can be compared directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Commenter,
    Annotator,
    Editor,
    Owner,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Commenter => "commenter",
            Self::Annotator => "annotator",
            Self::Editor => "editor",
            Self::Owner => "owner",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Viewer,
            Self::Commenter,
            Self::Annotator,
            Self::Editor,
            Self::Owner,
        ]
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

/// A role on one document, on top of what the user inherits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentGrant {
    pub document_id: DocumentId,
    pub user_id: UserId,
    pub role: Role,
    pub granted_at: DateTime<Utc>,
}

/// A role on a folder and everything inside it, at any depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderGrant {
    pub folder_id: FolderId,
    pub user_id: UserId,
    pub role: Role,
    pub granted_by: UserId,
    pub granted_at: DateTime<Utc>,
}

/// Where an item is, with what the caller has there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Open to the members of the teamspace and of its workspace.
    Teamspace {
        workspace: Option<Role>,
        teamspace: Option<Role>,
    },
    /// Outside any teamspace, where a workspace role gives nothing.
    Private { is_owner: bool },
    /// In another organization, where only a grant on the document counts.
    Elsewhere,
}

impl Place {
    /// The role that an item has from its place alone.
    pub fn role(self) -> Option<Role> {
        match self {
            Self::Teamspace {
                workspace,
                teamspace,
            } => workspace.max(teamspace),
            Self::Private { is_owner } => is_owner.then_some(Role::Owner),
            Self::Elsewhere => None,
        }
    }
}

/// Everything that can give a caller a role on a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentAccess {
    pub place: Place,
    /// The strongest role on the folders that contain it. None in another
    /// organization, as for links.
    pub folders: Option<Role>,
    pub grant: Option<Role>,
    /// The strongest usable link that the caller opened.
    pub link: Option<Role>,
}

impl DocumentAccess {
    /// The strongest one counts: no source lowers what another gives.
    pub fn role(self) -> Option<Role> {
        let inherited = self.place.role().max(self.folders);
        inherited.max(self.grant).max(self.link)
    }
}
