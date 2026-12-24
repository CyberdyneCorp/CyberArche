//! Share links and comments (permissions-sharing spec).

use crate::ids::{DocumentId, ShareLinkId, UserId};
use crate::memberships::Role;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharePermission {
    View,
    Comment,
    Edit,
}

impl SharePermission {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Comment => "comment",
            Self::Edit => "edit",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::View, Self::Comment, Self::Edit]
            .into_iter()
            .find(|permission| permission.as_str() == text)
    }

    pub fn as_role(self) -> Role {
        match self {
            Self::View => Role::Viewer,
            Self::Comment => Role::Commenter,
            Self::Edit => Role::Editor,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareLink {
    pub id: ShareLinkId,
    pub document_id: DocumentId,
    pub permission: SharePermission,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

impl ShareLink {
    pub fn is_usable(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|expiry| now < expiry)
    }

    pub fn revoke(mut self, now: DateTime<Utc>) -> Self {
        self.revoked_at = Some(now);
        self
    }
}

/// A user who opened a link has its permission for as long as it is usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareLinkOpening {
    pub link: ShareLink,
    pub user_id: UserId,
    pub opened_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub document_id: DocumentId,
    pub block_id: String,
    pub author_id: UserId,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolved_by: Option<UserId>,
}

impl Comment {
    pub fn resolve(mut self, by: UserId, now: DateTime<Utc>) -> Self {
        self.resolved_at = Some(now);
        self.resolved_by = Some(by);
        self
    }
}
