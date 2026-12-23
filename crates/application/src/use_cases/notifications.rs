//! The inbox, delivery preferences, dispatch and digest (notifications spec).

use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::notifications::{
    NotificationChannel, NotificationPreferencesRepository, NotificationRepository,
    PushSubscriptionRepository,
};
use crate::ports::telemetry::Clock;
use chrono::{DateTime, Duration, Utc};
use cyberarche_domain::ids::NotificationId;
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use cyberarche_domain::push::PushSubscription;
use std::sync::Arc;

/// How many items a digest quotes.
const DIGEST_ITEMS: usize = 10;

pub struct NotificationUseCases {
    pub notifications: Arc<dyn NotificationRepository>,
}

impl NotificationUseCases {
    pub async fn list(&self, caller: &CallerContext, limit: usize) -> AppResult<Vec<Notification>> {
        self.notifications
            .list_for_user(&caller.tenant_id, &caller.user_id, limit)
            .await
    }

    pub async fn unread_count(&self, caller: &CallerContext) -> AppResult<usize> {
        self.notifications
            .unread_count(&caller.tenant_id, &caller.user_id)
            .await
    }

    pub async fn mark_read(&self, caller: &CallerContext, id: &NotificationId) -> AppResult<()> {
        self.notifications
            .mark_read(&caller.tenant_id, &caller.user_id, id)
            .await
    }

    pub async fn mark_all_read(&self, caller: &CallerContext) -> AppResult<()> {
        self.notifications
            .mark_all_read(&caller.tenant_id, &caller.user_id)
            .await
    }
}

/// The toggles a user can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreferenceToggles {
    pub email_enabled: bool,
    pub push_enabled: bool,
    pub mentions_enabled: bool,
    pub agent_results_enabled: bool,
}

pub struct NotificationPreferencesUseCases {
    pub preferences: Arc<dyn NotificationPreferencesRepository>,
}

impl NotificationPreferencesUseCases {
    pub async fn get(&self, caller: &CallerContext) -> AppResult<NotificationPreferences> {
        let saved = self
            .preferences
            .get(&caller.tenant_id, &caller.user_id)
            .await?;
        Ok(saved.unwrap_or_else(|| {
            NotificationPreferences::defaults(caller.tenant_id.clone(), caller.user_id.clone())
        }))
    }

    /// Saves the toggles and the caller's verified email, and keeps the time of
    /// the last digest.
    pub async fn update(
        &self,
        caller: &CallerContext,
        toggles: PreferenceToggles,
    ) -> AppResult<NotificationPreferences> {
        let preferences = NotificationPreferences {
            email_enabled: toggles.email_enabled,
            push_enabled: toggles.push_enabled,
            mentions_enabled: toggles.mentions_enabled,
            agent_results_enabled: toggles.agent_results_enabled,
            email: caller.email.clone(),
            ..self.get(caller).await?
        };
        self.preferences.upsert(&preferences).await?;
        Ok(preferences)
    }
}

pub struct PushSubscriptionUseCases {
    pub subscriptions: Arc<dyn PushSubscriptionRepository>,
    pub clock: Arc<dyn Clock>,
}

impl PushSubscriptionUseCases {
    pub async fn subscribe(
        &self,
        caller: &CallerContext,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
    ) -> AppResult<()> {
        let subscription = PushSubscription {
            tenant_id: caller.tenant_id.clone(),
            user_id: caller.user_id.clone(),
            endpoint: endpoint.to_owned(),
            p256dh: p256dh.to_owned(),
            auth: auth.to_owned(),
            created_at: self.clock.now(),
        };
        self.subscriptions.add(&subscription).await
    }

    pub async fn unsubscribe(&self, caller: &CallerContext, endpoint: &str) -> AppResult<()> {
        self.subscriptions
            .remove(&caller.tenant_id, &caller.user_id, endpoint)
            .await
    }
}

/// Delivers to one channel. A failure is logged and otherwise ignored.
async fn deliver(channel: &dyn NotificationChannel, item: &Notification, email: Option<&str>) {
    if let Err(error) = channel.send(item, email).await {
        tracing::warn!(channel = channel.name(), %error, "notification delivery failed");
    }
}

/// Stores every notification in the inbox, then sends it to the channels the
/// recipient has enabled.
pub struct NotificationDispatcher {
    pub notifications: Arc<dyn NotificationRepository>,
    pub preferences: Arc<dyn NotificationPreferencesRepository>,
    pub channels: Vec<Arc<dyn NotificationChannel>>,
}

impl NotificationDispatcher {
    pub async fn notify(&self, notification: &Notification) -> AppResult<()> {
        self.notifications.add(notification).await?;
        if self.channels.is_empty() {
            return Ok(());
        }
        let (tenant, user) = (&notification.tenant_id, &notification.recipient_id);
        let saved = self.preferences.get(tenant, user).await?;
        let preferences = saved
            .unwrap_or_else(|| NotificationPreferences::defaults(tenant.clone(), user.clone()));
        if !preferences.kind_enabled(&notification.kind) {
            return Ok(());
        }
        for channel in &self.channels {
            if preferences.channel_enabled(channel.name()) {
                // The recipient may not be the caller, so no address is known.
                deliver(&**channel, notification, None).await;
            }
        }
        Ok(())
    }
}

/// Sends each user with email enabled one summary of their unread items. Items
/// stay unread.
pub struct NotificationDigestUseCases {
    pub notifications: Arc<dyn NotificationRepository>,
    pub preferences: Arc<dyn NotificationPreferencesRepository>,
    pub channels: Vec<Arc<dyn NotificationChannel>>,
    pub min_interval: Duration,
}

impl NotificationDigestUseCases {
    /// Sends the digests that are due and returns how many were sent.
    pub async fn run_due(&self, now: DateTime<Utc>) -> AppResult<usize> {
        if self.channels.is_empty() {
            return Ok(0);
        }
        let mut sent = 0;
        for recipient in self.preferences.list_email_recipients().await? {
            sent += usize::from(self.run_for(&recipient, now).await?);
        }
        Ok(sent)
    }

    async fn run_for(
        &self,
        recipient: &NotificationPreferences,
        now: DateTime<Utc>,
    ) -> AppResult<bool> {
        let (tenant, user) = (&recipient.tenant_id, &recipient.user_id);
        let last = recipient.last_digest_at;
        if last.is_some_and(|last| now - last < self.min_interval) {
            return Ok(false);
        }
        let items = self.notifications.unread_since(tenant, user, last).await?;
        let enabled =
            |channel: &&Arc<dyn NotificationChannel>| recipient.channel_enabled(channel.name());
        let channels: Vec<_> = self.channels.iter().filter(enabled).collect();
        if items.is_empty() || channels.is_empty() {
            return Ok(false);
        }
        let digest = digest(recipient, &items, now);
        for channel in channels {
            deliver(&**channel, &digest, recipient.email.as_deref()).await;
        }
        self.preferences.mark_digested(tenant, user, now).await?;
        Ok(true)
    }
}

fn digest(
    recipient: &NotificationPreferences,
    items: &[Notification],
    now: DateTime<Utc>,
) -> Notification {
    let mut lines = vec![format!("You have {} unread notifications", items.len())];
    lines.extend(
        items
            .iter()
            .take(DIGEST_ITEMS)
            .map(|item| item.snippet.clone()),
    );
    Notification {
        id: uuid::Uuid::new_v4().simple().to_string().into(),
        tenant_id: recipient.tenant_id.clone(),
        recipient_id: recipient.user_id.clone(),
        kind: "digest".to_owned(),
        actor_id: recipient.user_id.clone(),
        document_id: None,
        comment_id: None,
        snippet: lines.join("\n"),
        created_at: now,
        read: false,
    }
}
