use crate::world::*;
use cyberarche_application::ports::crdt::UpdateLog;
use cyberarche_application::ports::repositories::SnapshotRepository;
use cyberarche_application::use_cases::realtime::{
    COMPACTION_THRESHOLD, RealtimeUseCases, updates_channel,
};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::Permission;
use cyberarche_domain::sharing::SharePermission;
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, Text, Transact, Update};

fn load(state: &[u8]) -> Doc {
    let doc = Doc::new();
    doc.transact_mut()
        .apply_update(Update::decode_v1(state).unwrap())
        .unwrap();
    doc
}

fn text_of(state: &[u8]) -> String {
    let doc = load(state);
    let text = doc.get_or_insert_text("text");
    text.get_string(&doc.transact())
}

/// The update a client would send after typing at the start of the text.
fn typed(state: &[u8], insert: &str) -> Vec<u8> {
    let doc = load(state);
    let text = doc.get_or_insert_text("text");
    let mut txn = doc.transact_mut();
    text.insert(&mut txn, 0, insert);
    txn.encode_update_v1()
}

#[tokio::test]
async fn two_editors_converge() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let base = world
        .realtime
        .join(&alice(), &document.id)
        .await
        .unwrap()
        .state;
    let realtime = &world.realtime;
    realtime
        .apply(&alice(), &document.id, &typed(&base, "alice:"), None)
        .await
        .unwrap();
    realtime
        .apply(&bob(), &document.id, &typed(&base, "bob:"), None)
        .await
        .unwrap();

    let alices = text_of(
        &realtime
            .current_state(&alice(), &document.id)
            .await
            .unwrap(),
    );
    let bobs = text_of(&realtime.current_state(&bob(), &document.id).await.unwrap());
    assert_eq!(alices, bobs);
    assert!(
        alices.contains("alice:") && alices.contains("bob:"),
        "{alices}"
    );
}

#[tokio::test]
async fn late_joiner_receives_current_state() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &bob(), Role::Viewer).await;
    let base = world
        .realtime
        .join(&alice(), &document.id)
        .await
        .unwrap()
        .state;
    let update = typed(&base, "early content");
    world
        .realtime
        .apply(&alice(), &document.id, &update, None)
        .await
        .unwrap();
    let late = world
        .realtime
        .join(&bob(), &document.id)
        .await
        .unwrap()
        .state;
    assert_eq!(text_of(&late), "early content");
    assert!(!world.realtime.can_edit(&bob(), &document.id).await.unwrap());
    assert!(
        world
            .realtime
            .can_edit(&alice(), &document.id)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn joining_and_checking_access_give_the_current_role() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &bob(), Role::Viewer).await;
    let realtime = &world.realtime;
    let joined = realtime.join(&bob(), &document.id).await.unwrap().role;
    assert_eq!(joined, Role::Viewer);

    world.grant(&document, &bob(), Role::Annotator).await;
    let checked = realtime.check_access(&bob(), &document.id).await.unwrap();
    assert_eq!(checked, Role::Annotator);
    let refused = realtime.check_access(&carol(), &document.id).await;
    assert_fails!(refused, NotAuthorized);
}

#[tokio::test]
async fn reconstruct_after_restart() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let base = world
        .realtime
        .join(&alice(), &document.id)
        .await
        .unwrap()
        .state;
    let update = typed(&base, "durable");
    world
        .realtime
        .apply(&alice(), &document.id, &update, None)
        .await
        .unwrap();

    let old = &world.realtime;
    let restarted = RealtimeUseCases {
        documents: old.documents.clone(),
        update_log: world.update_log.clone(),
        engine: old.engine.clone(),
        access: old.access.clone(),
        snapshots: old.snapshots.clone(),
        clock: old.clock.clone(),
        ids: old.ids.clone(),
        bus: old.bus.clone(),
    };
    let state = restarted.join(&alice(), &document.id).await.unwrap().state;
    assert_eq!(text_of(&state), "durable");
}

#[tokio::test]
async fn viewer_update_is_rejected() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let state = world
        .realtime
        .join(&carol(), &document.id)
        .await
        .unwrap()
        .state;
    let update = typed(&state, "sneaky");
    let result = world
        .realtime
        .apply(&carol(), &document.id, &update, None)
        .await;
    assert_fails!(result, NotAuthorized);
    let state = world
        .realtime
        .current_state(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!(text_of(&state), "");
}

#[tokio::test]
async fn offline_edits_merge_on_reconnect() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let base = world
        .realtime
        .join(&alice(), &document.id)
        .await
        .unwrap()
        .state;
    for update in [typed(&base, "online "), typed(&base, "offline ")] {
        world
            .realtime
            .apply(&alice(), &document.id, &update, None)
            .await
            .unwrap();
    }
    let merged = text_of(
        &world
            .realtime
            .current_state(&alice(), &document.id)
            .await
            .unwrap(),
    );
    assert!(
        merged.contains("online ") && merged.contains("offline "),
        "{merged}"
    );
}

#[tokio::test]
async fn compaction_preserves_content_and_records_snapshot() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let mut state = world
        .realtime
        .current_state(&alice(), &document.id)
        .await
        .unwrap();
    for i in 0..COMPACTION_THRESHOLD + 5 {
        let update = typed(&state, &format!("{i},"));
        world
            .realtime
            .apply(&alice(), &document.id, &update, None)
            .await
            .unwrap();
        state = world
            .realtime
            .current_state(&alice(), &document.id)
            .await
            .unwrap();
    }
    assert!(world.update_log.count(&document.id).await.unwrap() < COMPACTION_THRESHOLD);
    let text = text_of(&state);
    assert!(text.ends_with(",0,") && text.starts_with("204,"), "{text}");
    let snapshot = world
        .snapshot_rows
        .latest(&document.id)
        .await
        .unwrap()
        .unwrap();
    assert!(snapshot.content.contains_key("blocks"));
    assert!(!snapshot.state_vector.is_empty());
}

#[tokio::test]
async fn accepted_updates_are_published() {
    let world = World::default();
    let (_, document) = world.shared_document("Doc").await;
    let channel = updates_channel(&document.id);
    let mut subscription = world.realtime.bus.subscribe(&channel).await.unwrap();
    let base = world
        .realtime
        .join(&alice(), &document.id)
        .await
        .unwrap()
        .state;
    let update = typed(&base, "live");
    world
        .realtime
        .apply(&alice(), &document.id, &update, None)
        .await
        .unwrap();
    assert_eq!(*subscription.recv().await.unwrap(), *update);
}

/// Regression: what a link gives was taken for the role of an owner while the graph gave
/// no answer, which turned their open document read-only (design D-7).
#[tokio::test]
async fn a_role_that_is_not_known_is_not_taken_for_a_lower_one() {
    let world = World::over_the_graph();
    let (_, document) = world.shared_document("Doc").await;
    let (alice, id) = (alice(), &document.id);
    let open_link = async |permission| {
        let link = world
            .sharing
            .create_share_link(&alice, id, permission, None);
        let link = link.await.unwrap().id;
        world.sharing.open_share_link(&alice, &link).await.unwrap();
    };
    open_link(SharePermission::View).await;
    let realtime = &world.realtime;
    assert!(realtime.can_edit(&alice, id).await.unwrap());
    let role = realtime.check_access(&alice, id).await;
    assert_eq!(role.unwrap(), Role::Owner);
    let (_, role) = world.documents.get_with_role(&alice, id).await.unwrap();
    assert_eq!(role, Role::Owner);

    world.stop_answering(&Permission::ALL);
    assert_fails!(realtime.can_edit(&alice, id).await, UpstreamUnavailable);
    assert_fails!(realtime.check_access(&alice, id).await, UpstreamUnavailable);
    assert_fails!(realtime.join(&alice, id).await, UpstreamUnavailable);
    let read = world.documents.get_with_role(&alice, id).await;
    assert_fails!(read, UpstreamUnavailable);
    // For reading, the link suffices.
    world.documents.get(&alice, id).await.unwrap();
    realtime.current_state(&alice, id).await.unwrap();

    world.stop_answering(&[]);
    open_link(SharePermission::Edit).await;
    world.stop_answering(&Permission::ALL);
    assert!(realtime.can_edit(&alice, id).await.unwrap());
}

#[tokio::test]
async fn whether_a_viewer_can_edit_is_known_without_a_failure() {
    let world = World::over_the_graph();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let (realtime, id) = (&world.realtime, &document.id);
    assert!(!realtime.can_edit(&carol(), id).await.unwrap());
    assert_fails!(realtime.can_edit(&bob(), id).await, NotAuthorized);
}
