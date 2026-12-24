use crate::world::*;
use cyberarche_application::ports::crdt::UpdateLog;
use cyberarche_application::ports::repositories::SnapshotRepository;
use cyberarche_application::use_cases::realtime::{
    COMPACTION_THRESHOLD, RealtimeUseCases, updates_channel,
};
use cyberarche_domain::memberships::Role;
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
    let (_, base) = world.realtime.join(&alice(), &document.id).await.unwrap();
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
    let (_, base) = world.realtime.join(&alice(), &document.id).await.unwrap();
    let update = typed(&base, "early content");
    world
        .realtime
        .apply(&alice(), &document.id, &update, None)
        .await
        .unwrap();
    let (_, late) = world.realtime.join(&bob(), &document.id).await.unwrap();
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
    let (joined, _) = realtime.join(&bob(), &document.id).await.unwrap();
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
    let (_, base) = world.realtime.join(&alice(), &document.id).await.unwrap();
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
    let (_, state) = restarted.join(&alice(), &document.id).await.unwrap();
    assert_eq!(text_of(&state), "durable");
}

#[tokio::test]
async fn viewer_update_is_rejected() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let (_, state) = world.realtime.join(&carol(), &document.id).await.unwrap();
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
    let (_, base) = world.realtime.join(&alice(), &document.id).await.unwrap();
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
    let (_, base) = world.realtime.join(&alice(), &document.id).await.unwrap();
    let update = typed(&base, "live");
    world
        .realtime
        .apply(&alice(), &document.id, &update, None)
        .await
        .unwrap();
    assert_eq!(*subscription.recv().await.unwrap(), *update);
}
