//! Notifications (notifications spec): a per-user inbox entry and preferences.

use crate::ids::{DocumentId, NotificationId, TenantId, UserId};
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: NotificationId,
    pub tenant_id: TenantId,
    pub recipient_id: UserId,
    /// "mention", "agent_task" or another kind.
    pub kind: String,
    pub actor_id: UserId,
    pub document_id: Option<DocumentId>,
    pub comment_id: Option<String>,
    pub snippet: String,
    pub created_at: DateTime<Utc>,
    pub read: bool,
}

/// In-app delivery is always on. These toggles gate the other channels and kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPreferences {
    pub tenant_id: TenantId,
    pub user_id: UserId,
    pub email_enabled: bool,
    pub push_enabled: bool,
    pub mentions_enabled: bool,
    pub agent_results_enabled: bool,
    /// Taken from verified claims when the user saves preferences.
    pub email: Option<String>,
    pub last_digest_at: Option<DateTime<Utc>>,
}

impl NotificationPreferences {
    pub fn defaults(tenant_id: TenantId, user_id: UserId) -> Self {
        Self {
            tenant_id,
            user_id,
            email_enabled: false,
            push_enabled: false,
            mentions_enabled: true,
            agent_results_enabled: true,
            email: None,
            last_digest_at: None,
        }
    }

    /// Whether a kind goes to external channels. Unknown kinds do.
    pub fn kind_enabled(&self, kind: &str) -> bool {
        match kind {
            "mention" => self.mentions_enabled,
            "agent_task" => self.agent_results_enabled,
            _ => true,
        }
    }

    /// Email and external webhooks both follow the email toggle.
    pub fn channel_enabled(&self, channel: &str) -> bool {
        if channel == "push" {
            self.push_enabled
        } else {
            self.email_enabled
        }
    }
}
