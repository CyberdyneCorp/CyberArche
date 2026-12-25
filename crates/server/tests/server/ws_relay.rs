//! The realtime relay: broadcasts, refused updates and close codes.

use crate::support::{
    Client, Service, Socket, blocks_after, edit, id, paragraph, serve_with_addresses,
};
use crate::unreliable_links::{Mode, UnreliableLinks};
use cyberarche_application::UseCases;
use cyberarche_domain::memberships::Role;
use cyberarche_http::ApiState;
use cyberarche_server::api_state;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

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

    let sent = edit("b1", "hello from first");
    first.send_update(&sent).await;
    let update = second.update().await;
    // The sender takes its own bytes coming back as the sign that they were stored.
    assert_eq!(first.update().await, sent);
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

/// Replaces the 20 seconds between two checks of a connection's access.
const SOON: Duration = Duration::from_millis(100);

/// The relay of `service`, which checks access often.
pub async fn attentive(service: &Service, cases: Arc<UseCases>) -> String {
    let state = ApiState {
        cases,
        ping_interval: SOON,
        ..api_state(&service.settings, &service.container)
    };
    serve_with_addresses(cyberarche_http::router(state).unwrap()).await
}

pub async fn connect(url: &str, document: &Value, user: &str) -> Socket {
    let token = format!("{user}-token");
    let mut socket = Socket::open(url, id(document), Some(&token)).await;
    socket.update().await;
    socket
}

/// Regression: access was checked only when joining, so someone who lost it
/// went on receiving edits.
#[tokio::test]
async fn losing_access_ends_a_live_connection() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, document) = live_document(&alice).await;
    let url = attentive(&service, service.container.cases.clone()).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let links = format!("/documents/{}/share-links", id(&document));
    let link = alice.create(&links, json!({"permission": "view"})).await;
    let bob = service.user("bob");
    bob.act(&format!("/share-links/{}/open", id(&link))).await;

    let mut visitor = connect(&url, &document, "bob").await;
    let mut member = connect(&url, &document, "carol").await;
    alice.delete(&format!("{links}/{}", id(&link))).await;
    assert_eq!(visitor.close_code().await, 4403);

    // Others stay connected, over several checks.
    tokio::time::sleep(SOON * 3).await;
    let left = json!({"type": "presence_left", "user_id": "bob"});
    assert_eq!(member.notice().await, left);
    alice.write(&document, json!([paragraph("b1", "on")])).await;
    assert_eq!(blocks_after(&[&member.update().await])[0].1, "on");

    let path = format!("/workspaces/{}/members/carol", id(&workspace));
    assert_eq!(alice.delete(&path).await.status, 204);
    assert_eq!(member.close_code().await, 4403);
}

#[tokio::test]
async fn clients_learn_their_role_before_the_content() {
    let service = Service::start().await;
    let (workspace, document) = live_document(&service.alice()).await;
    service.grant(&workspace, "bob", Role::Editor).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    for (user, role) in [("alice", "owner"), ("bob", "editor"), ("carol", "viewer")] {
        let mut socket = service.sync(&document, user).await;
        let expected = json!({"type": "access", "role": role});
        assert_eq!(socket.notice().await, expected, "{user}");
        socket.update().await;
    }
}

#[tokio::test]
async fn a_changed_role_is_told_once_on_the_open_connection() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, document) = live_document(&alice).await;
    let url = attentive(&service, service.container.cases.clone()).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let mut carol = connect(&url, &document, "carol").await;
    let grants = format!("/documents/{}/grants", id(&document));
    let access = |role: &str| json!({"type": "access", "role": role});

    let editor = json!({"user_id": "carol", "role": "editor"});
    alice.create(&grants, editor).await;
    assert_eq!(carol.notice().await, access("editor"));
    // After several more checks, the next message is the answer to this.
    tokio::time::sleep(SOON * 3).await;
    carol.send_update(b"\xff\xff\xffnot an update").await;
    assert_eq!(carol.notice().await["error"], "ValidationFailed");
    carol.send_update(&edit("b1", "now allowed")).await;
    assert_eq!(blocks_after(&[&carol.update().await])[0].1, "now allowed");

    alice.delete(&format!("{grants}/carol")).await;
    assert_eq!(carol.notice().await, access("viewer"));
    carol.send_update(&edit("b2", "too late")).await;
    assert_eq!(carol.notice().await["error"], "NotAuthorized");
}

/// Regression: when Write was given back before the next check, the role looked
/// unchanged and the client was never told that it may edit again.
#[tokio::test]
async fn the_role_is_told_again_after_a_refused_edit() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, document) = live_document(&alice).await;
    let url = attentive(&service, service.container.cases.clone()).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let mut carol = connect(&url, &document, "carol").await;

    // The role stays the same, as it does for a check that missed both changes.
    for _ in 0..2 {
        carol.send_update(&edit("b1", "refused")).await;
        assert_eq!(carol.notice().await["error"], "NotAuthorized");
        let viewer = json!({"type": "access", "role": "viewer"});
        assert_eq!(carol.notice().await, viewer);
    }
    // Once is enough: after more checks, the next message is the answer to this.
    tokio::time::sleep(SOON * 3).await;
    carol.send_update(&edit("b1", "refused")).await;
    assert_eq!(carol.notice().await["error"], "NotAuthorized");
}

#[tokio::test]
async fn trashing_a_document_ends_its_live_connections() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, document) = live_document(&alice).await;
    let url = attentive(&service, service.container.cases.clone()).await;
    let mut socket = connect(&url, &document, "alice").await;
    let trashed = alice.delete(&format!("/documents/{}", id(&document))).await;
    assert_eq!(trashed.status, 200);
    assert_eq!(socket.close_code().await, 4404);
}

/// Access must not be kept when it cannot be checked.
#[tokio::test]
async fn an_unknown_answer_ends_a_live_connection() {
    for broken in [Mode::Failing, Mode::Hanging] {
        let service = Service::start().await;
        let (workspace, document) = live_document(&service.alice()).await;
        service.grant(&workspace, "carol", Role::Viewer).await;
        let (switch, mode) = watch::channel(Mode::Working);
        let mut rows = service.container.repositories.clone();
        let stored = rows.share_links.clone();
        rows.share_links = Arc::new(UnreliableLinks { stored, mode });
        let cases = UseCases::new(&rows, &service.container.services);
        let url = attentive(&service, Arc::new(cases)).await;

        let mut viewer = connect(&url, &document, "carol").await;
        switch.send(broken).unwrap();
        assert_eq!(viewer.close_code().await, 1013, "{broken:?}");
    }
}
