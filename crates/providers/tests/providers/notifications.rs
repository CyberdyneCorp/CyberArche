use crate::support::{DOWN, Server, http};
use chrono::DateTime;
use cyberarche_application::ports::notifications::NotificationChannel;
use cyberarche_domain::notifications::Notification;
use cyberarche_providers::Webhook;
use serde_json::json;

pub fn notification(kind: &str) -> Notification {
    Notification {
        id: "n-1".into(),
        tenant_id: "acme".into(),
        recipient_id: "bob".into(),
        kind: kind.into(),
        actor_id: "alice".into(),
        document_id: Some("d-1".into()),
        comment_id: Some("c-1".into()),
        snippet: "hey @[bob]".into(),
        created_at: DateTime::UNIX_EPOCH,
        read: false,
    }
}

#[tokio::test]
async fn the_webhook_receives_the_notification() {
    // The answer does not matter.
    let server = Server::json(500, json!({})).await;
    let url = format!("{}/hook?key=1", server.url);
    let webhook = Webhook { url, http: http() };
    assert_eq!(webhook.name(), "webhook");
    webhook.send(&notification("mention"), None).await.unwrap();
    let request = server.request();
    assert_eq!((&*request.path, &*request.query["key"]), ("/hook", "1"));
    let expected = json!({
        "kind": "mention",
        "snippet": "hey @[bob]",
        "actor": "alice",
        "document_id": "d-1",
    });
    assert_eq!(request.json(), expected);
}

#[tokio::test]
async fn an_unreachable_webhook_is_an_error() {
    let url = DOWN.to_owned();
    let webhook = Webhook { url, http: http() };
    assert!(webhook.send(&notification("mention"), None).await.is_err());
}
