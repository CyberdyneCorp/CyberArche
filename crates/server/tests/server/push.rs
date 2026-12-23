use crate::support::{Service, with_tokens};
use reqwest::Method;
use serde_json::json;

const SUBSCRIPTIONS: &str = "/push/subscriptions";

fn subscription() -> serde_json::Value {
    let keys = json!({"p256dh": "the-key", "auth": "the-secret"});
    json!({"endpoint": "https://push.example/dev1", "keys": keys})
}

#[tokio::test]
async fn vapid_public_key_returns_configured_key() {
    let changes = [("push_vapid_public_key", "pub-key-123")];
    let service = Service::with(&changes, with_tokens()).await;
    let key = service.anonymous().read("/push/vapid-public-key").await;
    assert_eq!(key, json!({"key": "pub-key-123"}));
}

#[tokio::test]
async fn vapid_public_key_is_empty_when_unconfigured() {
    let service = Service::start().await;
    let key = service.anonymous().read("/push/vapid-public-key").await;
    assert_eq!(key, json!({"key": ""}));
}

#[tokio::test]
async fn subscribe_and_list_over_http() {
    let service = Service::start().await;
    let reply = service
        .user("bob")
        .post(SUBSCRIPTIONS, subscription())
        .await;
    assert_eq!(reply.status, 204);
    let subscriptions = &service.container.repositories.push_subscriptions;
    let stored = subscriptions
        .list_for_user(&"acme".into(), &"bob".into())
        .await;
    assert_eq!(stored.unwrap()[0].endpoint, "https://push.example/dev1");
}

#[tokio::test]
async fn unsubscribe_over_http() {
    let service = Service::start().await;
    let bob = service.user("bob");
    bob.post(SUBSCRIPTIONS, subscription()).await;
    let body = json!({"endpoint": "https://push.example/dev1"});
    let reply = bob.send(Method::DELETE, SUBSCRIPTIONS, Some(body)).await;
    assert_eq!(reply.status, 204);
    let subscriptions = &service.container.repositories.push_subscriptions;
    let stored = subscriptions
        .list_for_user(&"acme".into(), &"bob".into())
        .await;
    assert!(stored.unwrap().is_empty());
}

#[tokio::test]
async fn push_endpoints_require_auth() {
    let service = Service::start().await;
    let anonymous = service.anonymous();
    assert_eq!(
        anonymous.post(SUBSCRIPTIONS, subscription()).await.status,
        401
    );
    let body = Some(json!({"endpoint": "e"}));
    let reply = anonymous.send(Method::DELETE, SUBSCRIPTIONS, body).await;
    assert_eq!(reply.status, 401);
}
