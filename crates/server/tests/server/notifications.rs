use crate::support::{Service, id};
use serde_json::{Value, json};

/// Alice mentions Bob in a comment. Returns the document and the comment.
async fn mention_bob(service: &Service, body: &str) -> (Value, Value) {
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let invites = format!("/workspaces/{}/invites", id(&workspace));
    alice
        .create(&invites, json!({"user_id": "bob", "role": "editor"}))
        .await;
    // Bob may view a document of the teamspace, but not a private one.
    let teamspace = alice.teamspace(&workspace).await;
    let document = alice.team_document(&teamspace, "Doc").await;
    let comments = format!("/documents/{}/comments", id(&document));
    let comment = alice
        .create(&comments, json!({"block_id": "b1", "body": body}))
        .await;
    (document, comment)
}

async fn unread(service: &Service, user: &str) -> Value {
    let count = service.user(user).read("/notifications/unread-count").await;
    count["count"].clone()
}

#[tokio::test]
async fn mention_appears_in_recipients_inbox_over_http() {
    let service = Service::start().await;
    let (document, comment) = mention_bob(&service, "hey @[bob], look").await;
    let inbox = service.user("bob").read("/notifications").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1);
    let item = &inbox[0];
    assert_eq!(item["kind"], "mention");
    assert_eq!(item["actor_id"], "alice");
    assert_eq!(item["document_id"], document["id"]);
    assert_eq!(item["comment_id"], comment["id"]);
    assert!(item["snippet"].as_str().unwrap().contains("@[bob]"));
    assert_eq!(item["read"], false);
    assert!(item["created_at"].is_string());
}

#[tokio::test]
async fn inbox_and_unread_count_are_scoped_to_the_caller() {
    let service = Service::start().await;
    mention_bob(&service, "hey @[bob]").await;
    assert_eq!(service.alice().read("/notifications").await, json!([]));
    assert_eq!(unread(&service, "alice").await, 0);
    assert_eq!(unread(&service, "bob").await, 1);
}

#[tokio::test]
async fn mark_read_over_http_clears_unread() {
    let service = Service::start().await;
    mention_bob(&service, "hey @[bob]").await;
    let bob = service.user("bob");
    let inbox = bob.read("/notifications").await;
    let marked = bob
        .act(&format!("/notifications/{}/read", id(&inbox[0])))
        .await;
    assert_eq!(marked.status, 204);
    assert_eq!(unread(&service, "bob").await, 0);
    assert_eq!(bob.read("/notifications").await[0]["read"], true);
}

#[tokio::test]
async fn mark_all_read_over_http() {
    let service = Service::start().await;
    mention_bob(&service, "first @[bob]").await;
    mention_bob(&service, "second @[bob]").await;
    assert_eq!(unread(&service, "bob").await, 2);
    let bob = service.user("bob");
    assert_eq!(bob.act("/notifications/read-all").await.status, 204);
    assert_eq!(unread(&service, "bob").await, 0);
    let inbox = bob.read("/notifications").await;
    let mut items = inbox.as_array().unwrap().iter();
    assert!(items.all(|item| item["read"] == true));
}

#[tokio::test]
async fn marking_someone_elses_notification_is_a_noop() {
    let service = Service::start().await;
    mention_bob(&service, "hey @[bob]").await;
    let inbox = service.user("bob").read("/notifications").await;
    let path = format!("/notifications/{}/read", id(&inbox[0]));
    assert_eq!(service.alice().act(&path).await.status, 204);
    assert_eq!(unread(&service, "bob").await, 1);
}

#[tokio::test]
async fn notification_endpoints_require_auth() {
    let service = Service::start().await;
    let anonymous = service.anonymous();
    for path in ["/notifications", "/notifications/unread-count"] {
        assert_eq!(anonymous.get(path).await.status, 401);
    }
    for path in ["/notifications/n-1/read", "/notifications/read-all"] {
        assert_eq!(anonymous.act(path).await.status, 401);
    }
}

#[tokio::test]
async fn preferences_default_over_http() {
    let service = Service::start().await;
    let preferences = service.user("bob").read("/notification-preferences").await;
    let expected = json!({
        "email_enabled": false,
        "push_enabled": false,
        "mentions_enabled": true,
        "agent_results_enabled": true,
    });
    assert_eq!(preferences, expected);
}

#[tokio::test]
async fn update_preferences_over_http_persists() {
    let service = Service::start().await;
    let bob = service.user("bob");
    let body = json!({
        "email_enabled": true,
        "push_enabled": true,
        "mentions_enabled": false,
        "agent_results_enabled": true,
    });
    let updated = bob.put("/notification-preferences", body.clone()).await;
    assert_eq!(updated.status, 200);
    assert_eq!(updated.json(), body);
    assert_eq!(bob.read("/notification-preferences").await, body);
}

#[tokio::test]
async fn preferences_endpoints_require_auth() {
    let service = Service::start().await;
    let anonymous = service.anonymous();
    let path = "/notification-preferences";
    assert_eq!(anonymous.get(path).await.status, 401);
    assert_eq!(anonymous.put(path, json!({})).await.status, 401);
}
