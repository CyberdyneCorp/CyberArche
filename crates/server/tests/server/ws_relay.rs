//! The realtime relay: broadcasts, refused updates and close codes.

use crate::support::{Client, Service, Socket, blocks_after, edit, id, paragraph};
use cyberarche_domain::memberships::Role;
use serde_json::{Value, json};

async fn live_document(client: &Client) -> (Value, Value) {
    let workspace = client.workspace("RT").await;
    let team = client.teamspace(&workspace).await;
    let document = client.team_document(&team, "Live").await;
    (workspace, document)
}

async fn refusal(service: &Service, document: &str, token: Option<&str>) -> u16 {
    let mut socket = Socket::open(&service.url, document, token).await;
    socket.close_code().await
}

#[tokio::test]
async fn update_is_broadcast_to_other_peer() {
    let service = Service::start().await;
    let (_, document) = live_document(&service.alice()).await;
    let mut first = service.sync(&document, "alice").await;
    let mut second = service.sync(&document, "alice").await;
    first.update().await;
    second.update().await;

    first.send_update(&edit("b1", "hello from first")).await;
    let update = second.update().await;
    let expected = [("b1".to_owned(), "hello from first".to_owned())];
    assert_eq!(blocks_after(&[&update]), expected);
}

#[tokio::test]
async fn viewer_update_rejected_and_not_broadcast() {
    let service = Service::start().await;
    let (workspace, document) = live_document(&service.alice()).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let mut owner = service.sync(&document, "alice").await;
    let mut viewer = service.sync(&document, "carol").await;
    owner.update().await;
    viewer.update().await;

    viewer.send_update(&edit("b1", "viewer sneaks in")).await;
    let expected = json!({"type": "error", "error": "NotAuthorized"});
    assert_eq!(viewer.notice().await, expected);

    // The next thing the owner sees is a permitted edit.
    let mut editor = service.sync(&document, "alice").await;
    editor.update().await;
    editor.send_update(&edit("b2", "allowed")).await;
    assert_eq!(blocks_after(&[&owner.update().await])[0].0, "b2");
}

/// Regression: stored, it would make the document unreadable for everyone.
#[tokio::test]
async fn unreadable_updates_are_refused() {
    let service = Service::start().await;
    let (_, document) = live_document(&service.alice()).await;
    let mut socket = service.sync(&document, "alice").await;
    socket.update().await;
    socket.send_update(b"\xff\xff\xffnot an update").await;
    assert_eq!(socket.notice().await["error"], "ValidationFailed");
    socket.send_update(&edit("b1", "fine")).await;
    let path = format!("/documents/{}/blocks", id(&document));
    // The edit has been stored once another client can see it.
    let mut other = service.sync(&document, "alice").await;
    if blocks_after(&[&other.update().await]).is_empty() {
        other.update().await;
    }
    let content = service.alice().read(&path).await;
    assert_eq!(content["blocks"][0]["id"], "b1");
}

/// Regression: edits from HTTP and MCP must reach open editors.
#[tokio::test]
async fn agent_http_edit_reaches_open_websocket_clients() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, document) = live_document(&alice).await;
    let mut socket = service.sync(&document, "alice").await;
    socket.update().await;
    alice
        .write(&document, json!([paragraph("agent1", "live agent edit")]))
        .await;
    let update = socket.update().await;
    assert_eq!(blocks_after(&[&update])[0].1, "live agent edit");
}

#[tokio::test]
async fn missing_token_is_refused() {
    let service = Service::start().await;
    let (_, document) = live_document(&service.alice()).await;
    assert_eq!(refusal(&service, id(&document), None).await, 4401);
}

#[tokio::test]
async fn unknown_document_is_refused() {
    let service = Service::start().await;
    assert_eq!(refusal(&service, "nope", Some("alice-token")).await, 4404);
}

/// URLs end up in logs (security audit F-012).
#[tokio::test]
async fn token_in_query_string_is_ignored() {
    let service = Service::start().await;
    let (_, document) = live_document(&service.alice()).await;
    let path = format!("/documents/{}/sync?token=alice-token", id(&document));
    let mut socket = Socket::open_path(&service.url, &path, None).await;
    assert_eq!(socket.close_code().await, 4401);
}

#[tokio::test]
async fn join_without_any_role_is_refused() {
    let service = Service::start().await;
    let (_, document) = live_document(&service.alice()).await;
    let code = refusal(&service, id(&document), Some("eve-token")).await;
    assert_eq!(code, 4403);
}

#[tokio::test]
async fn viewer_may_join() {
    let service = Service::start().await;
    let (workspace, document) = live_document(&service.alice()).await;
    service.grant(&workspace, "dave", Role::Viewer).await;
    service.sync(&document, "dave").await.update().await;
}

#[tokio::test]
async fn snapshot_restore_reaches_open_websocket_clients() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, document) = live_document(&alice).await;
    let blocks = json!([paragraph("b1", "v1")]);
    alice.write(&document, blocks.clone()).await;
    let snapshots = format!("/documents/{}/snapshots", id(&document));
    let snapshot = alice
        .create(&snapshots, json!({"content": {"blocks": blocks}}))
        .await;
    alice.write(&document, json!([paragraph("b2", "v2")])).await;

    let mut socket = service.sync(&document, "alice").await;
    let state = socket.update().await;
    let ids = |updates: &[&[u8]]| -> Vec<String> {
        let blocks = blocks_after(updates).into_iter();
        blocks.map(|(id, _)| id).collect()
    };
    assert_eq!(ids(&[&state]), ["b1", "b2"]);

    let restored = alice
        .act(&format!("{snapshots}/{}/restore", id(&snapshot)))
        .await;
    assert_eq!(restored.status, 200);
    let change = socket.update().await;
    assert_eq!(ids(&[&state, &change]), ["b1"]);
}
