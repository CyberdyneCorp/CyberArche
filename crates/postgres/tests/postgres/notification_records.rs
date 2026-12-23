//! Notifications, preferences and push subscriptions.

use crate::support::*;
use cyberarche_application::ports::notifications::*;
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use cyberarche_domain::push::PushSubscription;
use cyberarche_postgres::*;

fn notification(id: &str, minutes: i64) -> Notification {
    Notification {
        id: id.into(),
        tenant_id: acme(),
        recipient_id: bob(),
        kind: "mention".into(),
        actor_id: alice(),
        document_id: Some("d-1".into()),
        comment_id: Some("c-1".into()),
        snippet: "hello".into(),
        created_at: minutes_later(minutes),
        read: false,
    }
}

fn ids(notifications: &[Notification]) -> Vec<&str> {
    notifications
        .iter()
        .map(|notification| notification.id.as_str())
        .collect()
}

#[tokio::test]
async fn notifications_are_listed_counted_and_marked() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresNotifications(db.clone());
    let bare = Notification {
        document_id: None,
        comment_id: None,
        ..notification("n-3", 3)
    };
    for notification in [&notification("n-1", 1), &notification("n-2", 2), &bare] {
        repository.add(notification).await.unwrap();
    }
    let (tenant, user) = (acme(), bob());
    let latest = repository.list_for_user(&tenant, &user, 2).await.unwrap();
    assert_eq!(latest, [bare, notification("n-2", 2)]);
    let unread = repository.unread_since(&tenant, &user, None).await.unwrap();
    assert_eq!(ids(&unread), ["n-3", "n-2", "n-1"]);
    let unread = repository
        .unread_since(&tenant, &user, Some(minutes_later(2)))
        .await
        .unwrap();
    assert_eq!(ids(&unread), ["n-3"]);

    repository
        .mark_read(&tenant, &alice(), &"n-1".into())
        .await
        .unwrap();
    assert_eq!(repository.unread_count(&tenant, &user).await.unwrap(), 3);
    repository
        .mark_read(&tenant, &user, &"n-1".into())
        .await
        .unwrap();
    assert_eq!(repository.unread_count(&tenant, &user).await.unwrap(), 2);
    repository.mark_all_read(&globex(), &user).await.unwrap();
    assert_eq!(repository.unread_count(&tenant, &user).await.unwrap(), 2);
    repository.mark_all_read(&tenant, &user).await.unwrap();
    assert_eq!(repository.unread_count(&tenant, &user).await.unwrap(), 0);
}

#[tokio::test]
async fn preferences_are_replaced_and_select_email_recipients() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let repository = PostgresNotificationPreferences(db.clone());
    let preferences = |user: &str, email: Option<&str>| NotificationPreferences {
        tenant_id: acme(),
        user_id: user.into(),
        email_enabled: true,
        push_enabled: false,
        mentions_enabled: true,
        agent_results_enabled: false,
        email: email.map(Into::into),
        last_digest_at: None,
    };
    assert_eq!(repository.get(&acme(), &bob()).await.unwrap(), None);
    let mut off = preferences("off", Some("off@example.com"));
    off.email_enabled = false;
    let bobs = preferences("bob", Some("bob@example.com"));
    for saved in [
        &preferences("bob", None),
        &preferences("empty", Some("")),
        &off,
        &bobs,
    ] {
        repository.upsert(saved).await.unwrap();
    }
    assert_eq!(
        repository.list_email_recipients().await.unwrap(),
        std::slice::from_ref(&bobs)
    );
    repository
        .mark_digested(&acme(), &bob(), minutes_later(4))
        .await
        .unwrap();
    let digested = NotificationPreferences {
        last_digest_at: Some(minutes_later(4)),
        ..bobs
    };
    assert_eq!(
        repository.get(&acme(), &bob()).await.unwrap(),
        Some(digested)
    );
}

#[tokio::test]
async fn a_push_endpoint_belongs_to_its_last_subscriber() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let repository = PostgresPushSubscriptions(db.clone());
    let subscription = |user: &str, endpoint: &str, minutes| PushSubscription {
        tenant_id: acme(),
        user_id: user.into(),
        endpoint: endpoint.into(),
        p256dh: format!("key-{user}"),
        auth: "auth".into(),
        created_at: minutes_later(minutes),
    };
    let (shared, own) = (
        subscription("bob", "https://push/1", 1),
        subscription("bob", "https://push/2", 0),
    );
    for added in [&subscription("alice", "https://push/1", 0), &shared, &own] {
        repository.add(added).await.unwrap();
    }
    assert!(
        repository
            .list_for_user(&acme(), &alice())
            .await
            .unwrap()
            .is_empty()
    );
    let listed = repository.list_for_user(&acme(), &bob()).await.unwrap();
    assert_eq!(listed, [own.clone(), shared]);

    repository
        .remove(&acme(), &alice(), "https://push/1")
        .await
        .unwrap();
    assert_eq!(
        repository
            .list_for_user(&acme(), &bob())
            .await
            .unwrap()
            .len(),
        2
    );
    repository
        .remove(&acme(), &bob(), "https://push/1")
        .await
        .unwrap();
    assert_eq!(
        repository.list_for_user(&acme(), &bob()).await.unwrap(),
        [own]
    );
    repository
        .remove_by_endpoint("https://push/2")
        .await
        .unwrap();
    assert!(
        repository
            .list_for_user(&acme(), &bob())
            .await
            .unwrap()
            .is_empty()
    );
}
