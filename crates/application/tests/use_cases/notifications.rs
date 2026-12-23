use crate::world::*;
use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::{MemoryNotifications, MemoryPreferences};
use cyberarche_application::ports::notifications::{
    NotificationChannel, NotificationPreferencesRepository, NotificationRepository,
};
use cyberarche_application::use_cases::notifications::{
    NotificationDigestUseCases, NotificationDispatcher, NotificationPreferencesUseCases,
    PreferenceToggles,
};
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use parking_lot::Mutex;
use std::sync::Arc;

/// Records each delivery, and then fails if it is `broken`.
struct Channel {
    name: &'static str,
    broken: bool,
    sent: Mutex<Vec<(Notification, Option<String>)>>,
}

impl Channel {
    fn new(name: &'static str) -> Arc<Self> {
        Arc::new(Self {
            name,
            broken: false,
            sent: Mutex::default(),
        })
    }

    fn count(&self) -> usize {
        self.sent.lock().len()
    }
}

#[async_trait]
impl NotificationChannel for Channel {
    fn name(&self) -> &str {
        self.name
    }

    async fn send(&self, item: &Notification, email: Option<&str>) -> AppResult<()> {
        self.sent
            .lock()
            .push((item.clone(), email.map(str::to_owned)));
        if self.broken {
            Err(anyhow::anyhow!("channel is down").into())
        } else {
            Ok(())
        }
    }
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 2, 1, 12, 0, 0).unwrap()
}

fn notification(id: &str, recipient: &str, created_at: DateTime<Utc>) -> Notification {
    Notification {
        id: id.into(),
        tenant_id: "acme".into(),
        recipient_id: recipient.into(),
        kind: "mention".to_owned(),
        actor_id: "alice".into(),
        document_id: Some("doc-1".into()),
        comment_id: Some("c-1".to_owned()),
        snippet: format!("snippet {id}"),
        created_at,
        read: false,
    }
}

fn preferences(user: &str) -> NotificationPreferences {
    NotificationPreferences::defaults("acme".into(), user.into())
}

fn with_email() -> NotificationPreferences {
    let email = Some("bob@acme.test".to_owned());
    NotificationPreferences {
        email_enabled: true,
        email,
        ..preferences("bob")
    }
}

#[derive(Default)]
struct Inbox {
    items: Arc<MemoryNotifications>,
    preferences: Arc<MemoryPreferences>,
}

impl Inbox {
    async fn prefer(&self, preferences: NotificationPreferences) {
        self.preferences.upsert(&preferences).await.unwrap();
    }

    async fn receive(&self, notification: Notification) {
        self.items.add(&notification).await.unwrap();
    }

    async fn stored(&self) -> Vec<Notification> {
        self.items
            .list_for_user(&"acme".into(), &"bob".into(), 50)
            .await
            .unwrap()
    }

    async fn last_digest_at(&self) -> Option<DateTime<Utc>> {
        let saved = self
            .preferences
            .get(&"acme".into(), &"bob".into())
            .await
            .unwrap();
        saved.unwrap().last_digest_at
    }

    async fn dispatch(&self, channels: &[Arc<Channel>]) {
        let dispatcher = NotificationDispatcher {
            notifications: self.items.clone(),
            preferences: self.preferences.clone(),
            channels: as_channels(channels),
        };
        dispatcher
            .notify(&notification("n-1", "bob", now()))
            .await
            .unwrap();
        assert_eq!(self.stored().await, [notification("n-1", "bob", now())]);
    }

    async fn digest(&self, channels: &[Arc<Channel>], interval: i64, at: DateTime<Utc>) -> usize {
        let digest = NotificationDigestUseCases {
            notifications: self.items.clone(),
            preferences: self.preferences.clone(),
            channels: as_channels(channels),
            min_interval: Duration::seconds(interval),
        };
        digest.run_due(at).await.unwrap()
    }
}

fn as_channels(channels: &[Arc<Channel>]) -> Vec<Arc<dyn NotificationChannel>> {
    channels
        .iter()
        .map(|channel| channel.clone() as Arc<dyn NotificationChannel>)
        .collect()
}

#[tokio::test]
async fn default_preferences_have_in_app_and_mentions_on() {
    let cases = NotificationPreferencesUseCases {
        preferences: Arc::default() as Arc<MemoryPreferences>,
    };
    let resolved = cases.get(&bob()).await.unwrap();
    assert!(resolved.mentions_enabled && resolved.agent_results_enabled);
    assert!(!resolved.email_enabled && !resolved.push_enabled);
}

#[tokio::test]
async fn update_preferences_persists() {
    let cases = NotificationPreferencesUseCases {
        preferences: Arc::default() as Arc<MemoryPreferences>,
    };
    let toggles = PreferenceToggles {
        email_enabled: true,
        push_enabled: false,
        mentions_enabled: false,
        agent_results_enabled: true,
    };
    cases.update(&bob(), toggles).await.unwrap();
    let resolved = cases.get(&bob()).await.unwrap();
    assert!(resolved.email_enabled && resolved.agent_results_enabled);
    assert!(!resolved.mentions_enabled && !resolved.push_enabled);
}

#[tokio::test]
async fn dispatcher_always_stores_in_app_even_without_channels() {
    Inbox::default().dispatch(&[]).await;
}

#[tokio::test]
async fn dispatcher_delivers_to_an_enabled_channel() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    let channel = Channel::new("webhook");
    inbox.dispatch(std::slice::from_ref(&channel)).await;
    assert_eq!(channel.count(), 1);
}

#[tokio::test]
async fn dispatcher_skips_a_channel_the_user_disabled() {
    let channel = Channel::new("webhook");
    Inbox::default()
        .dispatch(std::slice::from_ref(&channel))
        .await;
    assert_eq!(channel.count(), 0);
}

#[tokio::test]
async fn dispatcher_skips_a_disabled_kind() {
    let inbox = Inbox::default();
    inbox
        .prefer(NotificationPreferences {
            mentions_enabled: false,
            ..with_email()
        })
        .await;
    let channel = Channel::new("webhook");
    inbox.dispatch(std::slice::from_ref(&channel)).await;
    assert_eq!(channel.count(), 0);
}

#[tokio::test]
async fn unconfigured_channel_is_a_noop_but_still_stored() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    inbox.dispatch(&[]).await;
}

#[tokio::test]
async fn a_channel_that_raises_does_not_break_the_store() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    let broken = Arc::new(Channel {
        name: "webhook",
        broken: true,
        sent: Mutex::default(),
    });
    inbox.dispatch(std::slice::from_ref(&broken)).await;
    assert_eq!(broken.count(), 1);
}

#[tokio::test]
async fn digest_aggregates_unread_into_one_send_with_email() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    for i in 0..3 {
        let at = now() - Duration::minutes(3 - i);
        inbox
            .receive(notification(&format!("n-{i}"), "bob", at))
            .await;
    }
    let channel = Channel::new("webhook");
    assert_eq!(
        inbox
            .digest(std::slice::from_ref(&channel), 60, now())
            .await,
        1
    );
    assert_eq!(channel.count(), 1);
    let (digest, email) = channel.sent.lock()[0].clone();
    assert_eq!(email.as_deref(), Some("bob@acme.test"));
    assert_eq!(digest.kind, "digest");
    assert_eq!(digest.recipient_id.as_str(), "bob");
    assert_eq!(
        digest.snippet,
        "You have 3 unread notifications\nsnippet n-2\nsnippet n-1\nsnippet n-0"
    );
    assert_eq!(inbox.last_digest_at().await, Some(now()));
}

#[tokio::test]
async fn digest_respects_the_per_user_interval() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    inbox
        .receive(notification("n-1", "bob", now() - Duration::minutes(1)))
        .await;
    let channel = Channel::new("webhook");
    let channels = std::slice::from_ref(&channel);
    assert_eq!(inbox.digest(channels, 3600, now()).await, 1);
    let later = now() + Duration::seconds(10);
    inbox.receive(notification("n-2", "bob", later)).await;
    assert_eq!(inbox.digest(channels, 3600, later).await, 0);
    assert_eq!(channel.count(), 1);
}

#[tokio::test]
async fn digest_skips_when_nothing_unread_since_last_digest() {
    let inbox = Inbox::default();
    let last = now() - Duration::days(1);
    inbox
        .prefer(NotificationPreferences {
            last_digest_at: Some(last),
            ..with_email()
        })
        .await;
    inbox
        .receive(notification("n-1", "bob", last - Duration::hours(1)))
        .await;
    let channel = Channel::new("webhook");
    assert_eq!(
        inbox.digest(std::slice::from_ref(&channel), 1, now()).await,
        0
    );
    assert_eq!(channel.count(), 0);
    assert_eq!(inbox.last_digest_at().await, Some(last));
}

#[tokio::test]
async fn digest_only_considers_email_enabled_users_with_an_email() {
    let inbox = Inbox::default();
    inbox
        .prefer(NotificationPreferences {
            email_enabled: true,
            ..preferences("noemail")
        })
        .await;
    let email = Some("disabled@acme.test".to_owned());
    inbox
        .prefer(NotificationPreferences {
            email,
            ..preferences("disabled")
        })
        .await;
    inbox.receive(notification("n-1", "noemail", now())).await;
    inbox.receive(notification("n-2", "disabled", now())).await;
    let channel = Channel::new("webhook");
    assert_eq!(
        inbox.digest(std::slice::from_ref(&channel), 1, now()).await,
        0
    );
    assert_eq!(channel.count(), 0);
}

#[tokio::test]
async fn digest_skips_a_channel_the_user_disabled() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    inbox.receive(notification("n-1", "bob", now())).await;
    let push = Channel::new("push");
    assert_eq!(inbox.digest(std::slice::from_ref(&push), 1, now()).await, 0);
    assert_eq!(push.count(), 0);
    assert_eq!(inbox.last_digest_at().await, None);
}

#[tokio::test]
async fn digest_returns_zero_when_no_channels_configured() {
    let inbox = Inbox::default();
    inbox.prefer(with_email()).await;
    inbox.receive(notification("n-1", "bob", now())).await;
    assert_eq!(inbox.digest(&[], 1, now()).await, 0);
}

#[tokio::test]
async fn update_captures_caller_email_and_preserves_last_digest_at() {
    let inbox = Inbox::default();
    let last_digest_at = Some(now());
    inbox
        .prefer(NotificationPreferences {
            last_digest_at,
            ..preferences("bob")
        })
        .await;
    let cases = NotificationPreferencesUseCases {
        preferences: inbox.preferences.clone(),
    };
    let me = CallerContext {
        email: Some("bob@acme.test".to_owned()),
        ..bob()
    };
    let toggles = PreferenceToggles {
        email_enabled: true,
        push_enabled: false,
        mentions_enabled: true,
        agent_results_enabled: true,
    };
    let saved = cases.update(&me, toggles).await.unwrap();
    assert_eq!(saved.email.as_deref(), Some("bob@acme.test"));
    assert_eq!(saved.last_digest_at, last_digest_at);
}
