use crate::world::*;
use cyberarche_application::ports::crdt::{CrdtEngine, UpdateLog};
use cyberarche_application::use_cases::snapshots::NewSnapshot;
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::snapshots::{Snapshot, diff_blocks};
use cyberarche_domain::workspaces::Workspace;
use serde_json::{Map, Value, json};

/// A document whose first version holds block b1.
async fn first_version(world: &World) -> (Workspace, Document, Snapshot) {
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Doc").await;
    world
        .add_blocks(&document, &[paragraph("b1", "first")])
        .await;
    let version = record(world, &document, None).await;
    (workspace, document, version)
}

async fn record(world: &World, document: &Document, label: Option<&str>) -> Snapshot {
    let blocks = Value::Array(world.blocks(document).await);
    let new = NewSnapshot {
        content: Map::from_iter([("blocks".to_owned(), blocks)]),
        state_vector: b"sv".to_vec(),
        label: label.map(str::to_owned),
    };
    world
        .snapshots
        .record(&alice(), &document.id, new)
        .await
        .unwrap()
}

async fn delete_block(world: &World, document: &Document, id: &str) {
    let deleted = world
        .change(&alice(), document, |engine, state| {
            engine.delete_block(state, id)
        })
        .await;
    deleted.unwrap();
}

async fn set_text(world: &World, document: &Document, id: &str, text: &str) {
    let data = json!({ "text": text });
    let updated = world
        .change(&alice(), document, |engine, state| {
            engine.update_block(state, id, &data)
        })
        .await;
    updated.unwrap();
}

#[tokio::test]
async fn restore_replaces_the_live_document_content() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    delete_block(&world, &document, "b1").await;
    world
        .add_blocks(&document, &[paragraph("b2", "second")])
        .await;
    assert_eq!(block_ids(&world.blocks(&document).await), ["b2"]);
    world
        .snapshots
        .restore(&alice(), &document.id, &version.id)
        .await
        .unwrap();
    let live = world.blocks(&document).await;
    assert_eq!(
        (block_ids(&live), block_texts(&live)),
        (vec!["b1"], vec!["first"])
    );
}

#[tokio::test]
async fn restore_is_applied_through_the_crdt_update_log() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    world
        .add_blocks(&document, &[paragraph("b2", "second")])
        .await;
    let before = world.update_log.count(&document.id).await.unwrap();
    world
        .snapshots
        .restore(&alice(), &document.id, &version.id)
        .await
        .unwrap();
    let entries = world
        .update_log
        .list_for_document(&document.id)
        .await
        .unwrap();
    assert_eq!(entries.len(), before + 1);
    assert_eq!(entries[before].origin.as_deref(), Some("restore:alice"));
}

#[tokio::test]
async fn restore_records_a_new_snapshot_pointing_at_the_source() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    record(&world, &document, None).await;
    let restored = world
        .snapshots
        .restore(&alice(), &document.id, &version.id)
        .await
        .unwrap();
    assert_eq!(restored.restored_from, Some(version.id));
    let history = world.snapshots.list(&alice(), &document.id).await.unwrap();
    assert_eq!(history.iter().map(|s| s.seq).collect::<Vec<_>>(), [1, 2, 3]);
}

#[tokio::test]
async fn blocks_surviving_a_restore_keep_their_identity() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    set_text(&world, &document, "b1", "edited").await;
    world
        .sharing
        .add_comment(&alice(), &document.id, "b1", "anchored here")
        .await
        .unwrap();
    world
        .snapshots
        .restore(&alice(), &document.id, &version.id)
        .await
        .unwrap();
    let live = world.blocks(&document).await;
    assert_eq!(
        (block_ids(&live), block_texts(&live)),
        (vec!["b1"], vec!["first"])
    );
    let comments = world
        .sharing
        .list_comments(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!(comments[0].block_id, "b1");
}

#[tokio::test]
async fn restoring_the_same_snapshot_twice_is_idempotent() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    world
        .add_blocks(&document, &[paragraph("b2", "second")])
        .await;
    world
        .snapshots
        .restore(&alice(), &document.id, &version.id)
        .await
        .unwrap();
    let blocks = world.blocks(&document).await;
    let entries = world.update_log.count(&document.id).await.unwrap();
    world
        .snapshots
        .restore(&alice(), &document.id, &version.id)
        .await
        .unwrap();
    assert_eq!(world.blocks(&document).await, blocks);
    assert_eq!(world.update_log.count(&document.id).await.unwrap(), entries);
}

#[tokio::test]
async fn a_commenter_may_not_restore() {
    let world = World::default();
    let (workspace, document, version) = first_version(&world).await;
    world
        .add_blocks(&document, &[paragraph("b2", "second")])
        .await;
    world.invite(&workspace, &bob(), Role::Commenter).await;
    let result = world
        .snapshots
        .restore(&bob(), &document.id, &version.id)
        .await;
    assert_fails!(result, NotAuthorized);
    assert_eq!(block_ids(&world.blocks(&document).await), ["b1", "b2"]);
}

#[tokio::test]
async fn restoring_an_unknown_snapshot_fails() {
    let world = World::default();
    let (_, document, _) = first_version(&world).await;
    let result = world
        .snapshots
        .restore(&alice(), &document.id, &"nope".into())
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn restoring_malformed_content_leaves_the_document_alone() {
    let world = World::default();
    let (_, document, _) = first_version(&world).await;
    let content = Map::from_iter([("blocks".to_owned(), json!("not a list"))]);
    let new = NewSnapshot {
        content,
        ..NewSnapshot::default()
    };
    let bad = world
        .snapshots
        .record(&alice(), &document.id, new)
        .await
        .unwrap();
    let result = world
        .snapshots
        .restore(&alice(), &document.id, &bad.id)
        .await;
    assert_fails!(result, ValidationFailed);
    assert_eq!(block_ids(&world.blocks(&document).await), ["b1"]);
}

#[test]
fn diff_blocks_classifies_added_removed_modified_and_ignores_unchanged() {
    let old = [
        paragraph("b1", "keep"),
        paragraph("b2", "old text"),
        paragraph("b3", "gone"),
    ];
    let new = [
        paragraph("b1", "keep"),
        paragraph("b2", "new text"),
        paragraph("b4", "fresh"),
    ];
    let diff = diff_blocks(&old, &new);
    assert_eq!(block_ids(&diff.added), ["b4"]);
    assert_eq!(block_ids(&diff.removed), ["b3"]);
    assert_eq!(
        diff.modified,
        [json!({"id": "b2", "before": "old text", "after": "new text"})]
    );
}

#[test]
fn diff_blocks_of_identical_trees_is_empty() {
    let same = [paragraph("b1", "one"), paragraph("b2", "two")];
    let diff = diff_blocks(&same, &same);
    assert!(diff.added.is_empty() && diff.removed.is_empty() && diff.modified.is_empty());
}

#[tokio::test]
async fn diff_between_two_snapshots() {
    let world = World::default();
    let (_, document, v1) = first_version(&world).await;
    set_text(&world, &document, "b1", "edited").await;
    world
        .add_blocks(&document, &[paragraph("b2", "second")])
        .await;
    let v2 = record(&world, &document, None).await;
    let diff = world
        .snapshots
        .diff(&alice(), &document.id, &v1.id, Some(&v2.id))
        .await
        .unwrap();
    assert_eq!(block_ids(&diff.added), ["b2"]);
    assert!(diff.removed.is_empty());
    assert_eq!(
        diff.modified,
        [json!({"id": "b1", "before": "first", "after": "edited"})]
    );
}

#[tokio::test]
async fn diff_snapshot_against_current_document() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    delete_block(&world, &document, "b1").await;
    world
        .add_blocks(&document, &[paragraph("b2", "second")])
        .await;
    let diff = world
        .snapshots
        .diff(&alice(), &document.id, &version.id, None)
        .await
        .unwrap();
    assert_eq!(
        (block_ids(&diff.added), block_ids(&diff.removed)),
        (vec!["b2"], vec!["b1"])
    );
}

#[tokio::test]
async fn diff_of_an_unknown_snapshot_fails() {
    let world = World::default();
    let (_, document, _) = first_version(&world).await;
    let result = world
        .snapshots
        .diff(&alice(), &document.id, &"nope".into(), None)
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn diff_requires_view_access() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    let result = world
        .snapshots
        .diff(&bob(), &document.id, &version.id, None)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn label_persists_through_record() {
    let world = World::default();
    let (_, document, _) = first_version(&world).await;
    assert_eq!(
        record(&world, &document, Some("Draft 1"))
            .await
            .label
            .as_deref(),
        Some("Draft 1")
    );
    let listed = world.snapshots.list(&alice(), &document.id).await.unwrap();
    assert_eq!(listed[1].label.as_deref(), Some("Draft 1"));
}

#[tokio::test]
async fn rename_sets_the_label() {
    let world = World::default();
    let (_, document, version) = first_version(&world).await;
    assert_eq!(version.label, None);
    let snapshots = &world.snapshots;
    let renamed = snapshots
        .rename(&alice(), &document.id, &version.id, Some("Final"))
        .await;
    assert_eq!(renamed.unwrap().label.as_deref(), Some("Final"));
    let listed = snapshots.list(&alice(), &document.id).await.unwrap();
    assert_eq!(listed[0].label.as_deref(), Some("Final"));
}

#[tokio::test]
async fn rename_requires_edit_access() {
    let world = World::default();
    let (workspace, document, version) = first_version(&world).await;
    world.invite(&workspace, &bob(), Role::Commenter).await;
    let result = world
        .snapshots
        .rename(&bob(), &document.id, &version.id, Some("Nope"))
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn rename_of_an_unknown_snapshot_fails() {
    let world = World::default();
    let (_, document, _) = first_version(&world).await;
    let result = world
        .snapshots
        .rename(&alice(), &document.id, &"nope".into(), Some("x"))
        .await;
    assert_fails!(result, NotFound);
}
