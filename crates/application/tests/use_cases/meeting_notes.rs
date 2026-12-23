use crate::agent::{roles, says, sent};
use crate::world::*;
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::meeting_notes::NotesTarget;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;

const STRUCTURED: &str = "## Summary\n\nThe team synced.\n\n## Action Items\n\n- Alice: draft it\n";

async fn create(
    world: &World,
    caller: &CallerContext,
    workspace: &WorkspaceId,
    token: &str,
) -> AppResult<Document> {
    let target = NotesTarget {
        workspace_id: workspace.clone(),
        teamspace_id: None,
    };
    world
        .meeting_notes
        .create_from_recording(caller, target, "rec-1", token)
        .await
}

async fn documents(world: &World, workspace: &WorkspaceId) -> Vec<Document> {
    world
        .documents
        .children(&alice(), workspace, None)
        .await
        .unwrap()
}

#[tokio::test]
async fn create_from_recording_structures_and_populates_document() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    world.llm.script([says(STRUCTURED)]);
    let document = create(&world, &alice(), &id, "alice-token").await.unwrap();
    assert_eq!(document.title, "Weekly standup");
    let sent = sent(&world, 0);
    assert_eq!(roles(&sent), ["system", "user"]);
    assert!(sent[1].1.contains("Alice: hello everyone. Bob: hi."));
    assert!(
        sent[1]
            .1
            .contains("Provider action items (hint):\n- Alice: draft the spec")
    );
    let call = ("alice-token".to_owned(), "rec-1".to_owned());
    assert_eq!(world.meetings.calls(), [call]);
    let blocks = world.blocks(&document).await;
    let expected = [
        "Summary",
        "The team synced.",
        "Action Items",
        "Alice: draft it",
    ];
    assert_eq!(block_texts(&blocks), expected);
}

#[tokio::test]
async fn list_recordings_returns_the_providers_recordings() {
    let world = World::default();
    let recordings = world
        .meeting_notes
        .list_recordings("alice-token", 20)
        .await
        .unwrap();
    assert_eq!(recordings.len(), 1);
    assert_eq!(recordings[0].id, "rec-1");
    assert_eq!(world.meetings.calls()[0].0, "alice-token");
}

#[tokio::test]
async fn viewer_without_edit_access_is_refused_and_no_document_created() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    assert_fails!(
        create(&world, &carol(), &workspace.id, "carol-token").await,
        NotAuthorized
    );
    assert!(documents(&world, &workspace.id).await.is_empty());
}

#[tokio::test]
async fn meetings_not_configured_raises_and_creates_no_document() {
    let mut world = World::default();
    let id = world.workspace("Docs").await.id;
    world.meeting_notes.meetings = None;
    assert_fails!(
        create(&world, &alice(), &id, "alice-token").await,
        ValidationFailed
    );
    assert!(documents(&world, &id).await.is_empty());
    assert!(world.llm.requests().is_empty());
}

#[tokio::test]
async fn list_recordings_raises_when_not_configured() {
    let mut world = World::default();
    world.meeting_notes.meetings = None;
    let result = world.meeting_notes.list_recordings("alice-token", 20).await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn missing_access_token_raises_sign_in_required() {
    let world = World::default();
    let id = world.workspace("Docs").await.id;
    assert_fails!(create(&world, &alice(), &id, "").await, NotAuthenticated);
    assert!(documents(&world, &id).await.is_empty());
}
