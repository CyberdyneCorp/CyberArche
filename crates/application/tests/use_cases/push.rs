use crate::world::*;
use cyberarche_application::memory::{FixedClock, MemoryPushSubscriptions};
use cyberarche_application::ports::notifications::PushSubscriptionRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::notifications::PushSubscriptionUseCases;
use cyberarche_domain::push::PushSubscription;
use std::sync::Arc;

fn cases() -> (Arc<MemoryPushSubscriptions>, PushSubscriptionUseCases) {
    let rows = Arc::new(MemoryPushSubscriptions::default());
    let clock = Arc::new(FixedClock::default());
    (
        rows.clone(),
        PushSubscriptionUseCases {
            subscriptions: rows,
            clock,
        },
    )
}

#[tokio::test]
async fn subscribe_adds_a_subscription_for_the_caller() {
    let (rows, cases) = cases();
    cases
        .subscribe(&bob(), "https://push/x", "key", "secret")
        .await
        .unwrap();
    let expected = PushSubscription {
        tenant_id: "acme".into(),
        user_id: "bob".into(),
        endpoint: "https://push/x".to_owned(),
        p256dh: "key".to_owned(),
        auth: "secret".to_owned(),
        created_at: FixedClock::default().now(),
    };
    let stored = rows
        .list_for_user(&"acme".into(), &"bob".into())
        .await
        .unwrap();
    assert_eq!(stored, [expected]);
}

#[tokio::test]
async fn unsubscribe_removes_only_the_callers_subscription() {
    let (rows, cases) = cases();
    cases
        .subscribe(&bob(), "https://push/bob", "k", "a")
        .await
        .unwrap();
    cases
        .subscribe(&alice(), "https://push/alice", "k", "a")
        .await
        .unwrap();
    let count = async |user: &str| {
        rows.list_for_user(&"acme".into(), &user.into())
            .await
            .unwrap()
            .len()
    };
    cases
        .unsubscribe(&bob(), "https://push/alice")
        .await
        .unwrap();
    assert_eq!(count("alice").await, 1);
    cases.unsubscribe(&bob(), "https://push/bob").await.unwrap();
    assert_eq!((count("bob").await, count("alice").await), (0, 1));
}
