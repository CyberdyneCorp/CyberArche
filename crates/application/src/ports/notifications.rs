use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::{NotificationId, TenantId, UserId};
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use cyberarche_domain::push::PushSubscription;

/// Lists are newest first.
#[async_trait]
pub trait NotificationRepository: Send + Sync {
    async fn add(&self, notification: &Notification) -> AppResult<()>;
    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
        limit: usize,
    ) -> AppResult<Vec<Notification>>;
    async fn unread_count(&self, tenant: &TenantId, user: &UserId) -> AppResult<usize>;
    /// Unread items created strictly after `since`, or all of them.
    async fn unread_since(
        &self,
        tenant: &TenantId,
        user: &UserId,
        since: Option<DateTime<Utc>>,
    ) -> AppResult<Vec<Notification>>;
    /// Does nothing when the notification is not the user's.
    async fn mark_read(
        &self,
        tenant: &TenantId,
        user: &UserId,
        id: &NotificationId,
    ) -> AppResult<()>;
    async fn mark_all_read(&self, tenant: &TenantId, user: &UserId) -> AppResult<()>;
}

#[async_trait]
pub trait NotificationPreferencesRepository: Send + Sync {
    async fn get(
        &self,
        tenant: &TenantId,
        user: &UserId,
    ) -> AppResult<Option<NotificationPreferences>>;
    async fn upsert(&self, preferences: &NotificationPreferences) -> AppResult<()>;
    /// Users of every tenant with email delivery on and an address. Only for the
    /// digest job.
    async fn list_email_recipients(&self) -> AppResult<Vec<NotificationPreferences>>;
    async fn mark_digested(
        &self,
        tenant: &TenantId,
        user: &UserId,
        at: DateTime<Utc>,
    ) -> AppResult<()>;
}

/// Browser push subscriptions; the endpoint is unique across all users.
#[async_trait]
pub trait PushSubscriptionRepository: Send + Sync {
    async fn add(&self, subscription: &PushSubscription) -> AppResult<()>;
    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
    ) -> AppResult<Vec<PushSubscription>>;
    /// Does nothing when the subscription is not the user's.
    async fn remove(&self, tenant: &TenantId, user: &UserId, endpoint: &str) -> AppResult<()>;
    /// Removes an endpoint the push service has expired, whoever owns it.
    async fn remove_by_endpoint(&self, endpoint: &str) -> AppResult<()>;
}

/// An outbound delivery channel. Its failures never affect the in-app inbox.
#[async_trait]
pub trait NotificationChannel: Send + Sync {
    /// "push", "webhook" and so on; preferences are matched against it.
    fn name(&self) -> &str;
    async fn send(
        &self,
        notification: &Notification,
        recipient_email: Option<&str>,
    ) -> AppResult<()>;
}
