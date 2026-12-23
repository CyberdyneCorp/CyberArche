//! A browser's Web Push subscription (notifications spec).

use crate::ids::{TenantId, UserId};
use chrono::{DateTime, Utc};

/// One per device. The keys encrypt the payload (RFC 8291).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushSubscription {
    pub tenant_id: TenantId,
    pub user_id: UserId,
    /// The push service URL, and the natural unique key.
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub created_at: DateTime<Utc>,
}
