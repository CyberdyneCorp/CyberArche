use crate::agent::{question, says, uses};
use crate::world::*;
use cyberarche_application::ports::google_workspace::{
    ConnectionOwner, GoogleConnectionRepository, NewCalendarEvent,
};
use cyberarche_domain::google_workspace::{
    GoogleConnection, STATUS_NEEDS_RECONNECT, scopes_for_groups,
};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::workspaces::Workspace;
use serde_json::json;

const TWO_HOURS: i64 = 2 * 3600;

/// Runs the consent and callback flow for alice.
pub async fn connect(world: &World, workspace: &Workspace, groups: &[&str]) -> GoogleConnection {
    let chosen: Vec<String> = groups.iter().map(|group| (*group).to_owned()).collect();
    let url = world
        .google
        .connect(&alice(), &workspace.id, &chosen)
        .await
        .unwrap();
    for scope in scopes_for_groups(groups) {
        assert!(url.contains(scope), "{url}");
    }
    let state = url
        .split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    world
        .google
        .complete_connect(state, "auth-code")
        .await
        .unwrap()
}

async fn connected(groups: &[&str]) -> (World, Workspace) {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    connect(&world, &workspace, groups).await;
    (world, workspace)
}

#[tokio::test]
async fn complete_oauth_stores_connection() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let connection = connect(&world, &workspace, &["gmail_read", "calendar"]).await;
    assert_eq!(connection.status, "connected");
    let status = world
        .google
        .status(&alice(), &workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.google_email, "user@example.com");
}

#[tokio::test]
async fn consent_requests_only_chosen_group() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let groups = ["calendar".to_owned()];
    let url = world
        .google
        .connect(&alice(), &workspace.id, &groups)
        .await
        .unwrap();
    assert!(
        url.contains("calendar") && !url.contains("gmail") && !url.contains("drive"),
        "{url}"
    );
    assert_fails!(
        world.google.connect(&alice(), &workspace.id, &[]).await,
        ValidationFailed
    );
}

#[tokio::test]
async fn callback_rejects_bad_state() {
    let world = World::default();
    for state in ["not-a-valid-state", "", "AAAA"] {
        assert_fails!(
            world.google.complete_connect(state, "code").await,
            ValidationFailed
        );
    }
}

#[tokio::test]
async fn tokens_are_never_returned_in_plaintext() {
    let (world, workspace) = connected(&["gmail_read"]).await;
    let status = world.google.status(&alice(), &workspace.id).await.unwrap();
    assert!(!format!("{status:?}").contains("access-auth-code"));
    let owner = ConnectionOwner {
        tenant_id: alice().tenant_id,
        workspace_id: workspace.id,
        user_id: alice().user_id,
    };
    let tokens = world
        .google_rows
        .read_tokens(&owner)
        .await
        .unwrap()
        .unwrap();
    assert!(!String::from_utf8_lossy(&tokens.access).contains("access-auth-code"));
}

#[tokio::test]
async fn expired_token_is_refreshed() {
    let (world, workspace) = connected(&["gmail_read"]).await;
    world
        .google
        .gmail_search(&alice(), &workspace.id, "hi")
        .await
        .unwrap();
    world.clock.tick(TWO_HOURS);
    world
        .google
        .gmail_search(&alice(), &workspace.id, "hi")
        .await
        .unwrap();
    assert_eq!(
        world.google_port.tokens_used(),
        ["access-auth-code", "access-refreshed"]
    );
}

#[tokio::test]
async fn refresh_failure_sets_needs_reconnect() {
    let (world, workspace) = connected(&["gmail_read"]).await;
    world.clock.tick(TWO_HOURS);
    world.google_port.fail_refresh();
    let result = world
        .google
        .gmail_search(&alice(), &workspace.id, "hi")
        .await;
    assert_fails!(result, ValidationFailed);
    let status = world
        .google
        .status(&alice(), &workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.status, STATUS_NEEDS_RECONNECT);
}

#[tokio::test]
async fn missing_scope_blocks_tool_without_calling_google() {
    let (world, workspace) = connected(&["calendar"]).await;
    let result = world
        .google
        .gmail_search(&alice(), &workspace.id, "hi")
        .await;
    assert_fails!(result, ValidationFailed);
    assert!(world.google_port.tokens_used().is_empty());
}

#[tokio::test]
async fn agent_can_create_a_calendar_event() {
    let (world, workspace) = connected(&["calendar"]).await;
    let event = NewCalendarEvent {
        summary: "Sync".to_owned(),
        start: "2026-07-20T09:00:00Z".to_owned(),
        end: "2026-07-20T09:30:00Z".to_owned(),
        attendees: vec!["x@y.com".to_owned()],
    };
    let id = world
        .google
        .calendar_create_event(&alice(), &workspace.id, &event)
        .await
        .unwrap();
    assert_eq!(id, "event-1");
    assert_eq!(world.google_port.events(), [event]);
}

#[tokio::test]
async fn sheets_and_slides_are_read_only() {
    let (world, workspace) = connected(&["sheets", "slides"]).await;
    let sheet = world
        .google
        .sheets_read(&alice(), &workspace.id, "sheet-1", "")
        .await
        .unwrap();
    assert!(sheet.contains("sheet-1"));
    let deck = world
        .google
        .slides_read(&alice(), &workspace.id, "deck-1")
        .await
        .unwrap();
    assert!(deck.contains("deck-1"));
}

#[tokio::test]
async fn sheets_blocked_without_scope() {
    let (world, workspace) = connected(&["gmail_read"]).await;
    let result = world
        .google
        .sheets_read(&alice(), &workspace.id, "sheet-1", "")
        .await;
    assert_fails!(result, ValidationFailed);
    assert!(world.google_port.tokens_used().is_empty());
}

#[tokio::test]
async fn imported_docs_name_their_source() {
    let (world, workspace) = connected(&["drive"]).await;
    let blocks = world
        .google
        .import_doc(&alice(), &workspace.id, "D1")
        .await
        .unwrap();
    assert_eq!(block_texts(&blocks), ["Imported", "from doc D1"]);
    assert!(
        blocks
            .iter()
            .all(|block| block["data"]["source_doc"] == "D1")
    );
}

#[tokio::test]
async fn user_b_cannot_use_user_a_connection() {
    let (world, workspace) = connected(&["gmail_read"]).await;
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_eq!(
        world.google.status(&bob(), &workspace.id).await.unwrap(),
        None
    );
    let result = world.google.gmail_search(&bob(), &workspace.id, "hi").await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn disconnect_revokes_and_removes() {
    let (world, workspace) = connected(&["gmail_read"]).await;
    world
        .google
        .disconnect(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(world.google_port.revoked(), ["refresh-auth-code"]);
    assert_eq!(
        world.google.status(&alice(), &workspace.id).await.unwrap(),
        None
    );
    let result = world
        .google
        .gmail_search(&alice(), &workspace.id, "hi")
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn google_tools_appear_only_when_connected() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    let google_tools = async || {
        world
            .agent
            .ask(&alice(), &document.id, &question("hi"))
            .await
            .unwrap();
        let tools = world.llm.requests().pop().unwrap().tools;
        let names = tools.into_iter().map(|tool| tool.name);
        names
            .filter(|name| name.starts_with("google_"))
            .collect::<Vec<_>>()
    };
    assert!(google_tools().await.is_empty());
    connect(&world, &workspace, &["gmail_read"]).await;
    assert_eq!(
        google_tools().await,
        ["google_gmail_search", "google_gmail_read"]
    );
}

#[tokio::test]
async fn agent_imports_a_google_doc_as_blocks() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    connect(&world, &workspace, &["drive"]).await;
    world.llm.script([
        uses("google_import_doc", json!({"doc_id": "D1"})),
        says("Imported."),
    ]);
    world
        .agent
        .ask(&alice(), &document.id, &question("import doc D1"))
        .await
        .unwrap();
    assert_eq!(
        block_texts(&world.blocks(&document).await),
        ["Imported", "from doc D1"]
    );
}
