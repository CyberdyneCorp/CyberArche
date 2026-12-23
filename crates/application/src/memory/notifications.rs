use super::table::Table;
use crate::error::AppResult;
use crate::ports::notifications::{
    NotificationPreferencesRepository, NotificationRepository, PushSubscriptionRepository,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::{NotificationId, TenantId, UserId};
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use cyberarche_domain::push::PushSubscription;
use std::cmp::Reverse;

#[derive(Debug, Default)]
pub struct MemoryNotifications(Table<NotificationId, Notification>);

fn is_for(item: &Notification, tenant: &TenantId, user: &UserId) -> bool {
    item.tenant_id == *tenant && item.recipient_id == *user
}

#[async_trait]
impl NotificationRepository for MemoryNotifications {
    async fn add(&self, notification: &Notification) -> AppResult<()> {
        self.0.put(notification.id.clone(), notification.clone());
        Ok(())
    }

    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
        limit: usize,
    ) -> AppResult<Vec<Notification>> {
        let mut items = self.0.select(|item| is_for(item, tenant, user));
        items.sort_by_key(|item| Reverse(item.created_at));
        items.truncate(limit);
        Ok(items)
    }

    async fn unread_count(&self, tenant: &TenantId, user: &UserId) -> AppResult<usize> {
        Ok(self.unread_since(tenant, user, None).await?.len())
    }

    async fn unread_since(
        &self,
        tenant: &TenantId,
        user: &UserId,
        since: Option<DateTime<Utc>>,
    ) -> AppResult<Vec<Notification>> {
        let mut items = self.0.select(|item| {
            is_for(item, tenant, user)
                && !item.read
                && since.is_none_or(|since| item.created_at > since)
        });
        items.sort_by_key(|item| Reverse(item.created_at));
        Ok(items)
    }

    async fn mark_read(
        &self,
        tenant: &TenantId,
        user: &UserId,
        id: &NotificationId,
    ) -> AppResult<()> {
        let own = |item: &Notification| item.id == *id && is_for(item, tenant, user);
        self.0.update_where(own, |item| item.read = true);
        Ok(())
    }

    async fn mark_all_read(&self, tenant: &TenantId, user: &UserId) -> AppResult<()> {
        self.0
            .update_where(|item| is_for(item, tenant, user), |item| item.read = true);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryPreferences(Table<(TenantId, UserId), NotificationPreferences>);

#[async_trait]
impl NotificationPreferencesRepository for MemoryPreferences {
    async fn get(
        &self,
        tenant: &TenantId,
        user: &UserId,
    ) -> AppResult<Option<NotificationPreferences>> {
        Ok(self.0.get(&(tenant.clone(), user.clone())))
    }

    async fn upsert(&self, preferences: &NotificationPreferences) -> AppResult<()> {
        let key = (preferences.tenant_id.clone(), preferences.user_id.clone());
        self.0.put(key, preferences.clone());
        Ok(())
    }

    async fn list_email_recipients(&self) -> AppResult<Vec<NotificationPreferences>> {
        Ok(self
            .0
            .select(|p| p.email_enabled && p.email.as_deref().is_some_and(|e| !e.is_empty())))
    }

    async fn mark_digested(
        &self,
        tenant: &TenantId,
        user: &UserId,
        at: DateTime<Utc>,
    ) -> AppResult<()> {
        let own = |p: &NotificationPreferences| p.tenant_id == *tenant && p.user_id == *user;
        self.0
            .update_where(own, |preferences| preferences.last_digest_at = Some(at));
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryPushSubscriptions(Table<String, PushSubscription>);

#[async_trait]
impl PushSubscriptionRepository for MemoryPushSubscriptions {
    async fn add(&self, subscription: &PushSubscription) -> AppResult<()> {
        self.0
            .put(subscription.endpoint.clone(), subscription.clone());
        Ok(())
    }

    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
    ) -> AppResult<Vec<PushSubscription>> {
        Ok(self
            .0
            .select(|s| s.tenant_id == *tenant && s.user_id == *user))
    }

    async fn remove(&self, tenant: &TenantId, user: &UserId, endpoint: &str) -> AppResult<()> {
        let own = |s: &PushSubscription| s.tenant_id == *tenant && s.user_id == *user;
        self.0.retain(|s| s.endpoint != endpoint || !own(s));
        Ok(())
    }

    async fn remove_by_endpoint(&self, endpoint: &str) -> AppResult<()> {
        self.0.remove(&endpoint.to_owned());
        Ok(())
    }
}
