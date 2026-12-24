use crate::world::*;
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::crdt::{CrdtEngine, UpdateLog};
use cyberarche_application::ports::repositories::SnapshotRepository;
use cyberarche_application::use_cases::annotations::{AnnotationChanges, NewAnnotation};
use cyberarche_application::use_cases::realtime::{FRAME_CONTROL, ORIGIN_BYTES, peer_channel};
use cyberarche_domain::annotations::{
    Anchor, Annotation, AnnotationColour, MAX_ANNOTATIONS_PER_DOCUMENT, MAX_NOTE_BYTES,
};
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::sharing::SharePermission;
use cyberarche_domain::workspaces::Workspace;
use serde_json::{Value, json};

const TEXT: &str = "The quick brown fox";

/// A document with one block that says `TEXT`, where bob has the given role.
async fn annotated_by(role: Role) -> (World, Workspace, Document) {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &bob(), role).await;
    world.add_blocks(&document, &[paragraph("b1", TEXT)]).await;
    (world, workspace, document)
}

fn anchor(block: &str, start: usize, quote: &str) -> Anchor {
    Anchor {
        block_id: block.into(),
        start,
        end: start + quote.chars().count(),
        quote: quote.into(),
        prefix: String::new(),
        suffix: String::new(),
    }
}

fn highlight(start: usize, quote: &str) -> NewAnnotation {
    NewAnnotation {
        anchor: anchor("b1", start, quote),
        colour: AnnotationColour::Yellow,
        note: Some("why quick?".into()),
    }
}

impl World {
    async fn annotate(&self, user: &CallerContext, on: &Document) -> AppResult<Annotation> {
        let new = highlight(4, "quick");
        self.annotations.create(user, &on.id, new).await
    }

    async fn annotation_count(&self, document: &Document) -> usize {
        let listed = self.annotations.list(&alice(), &document.id).await;
        listed.unwrap().len()
    }
}

fn recolour() -> AnnotationChanges {
    AnnotationChanges {
        colour: Some(AnnotationColour::Pink),
        ..AnnotationChanges::default()
    }
}

#[tokio::test]
async fn annotators_and_above_create_and_every_reader_sees_it() {
    for (role, may_create) in [
        (Role::Viewer, false),
        (Role::Commenter, false),
        (Role::Annotator, true),
        (Role::Editor, true),
        (Role::Owner, true),
    ] {
        let (world, _, document) = annotated_by(role).await;
        let by_alice = world.annotate(&alice(), &document).await.unwrap();
        let created = world.annotate(&bob(), &document).await;
        if !may_create {
            assert_fails!(&created, NotAuthorized);
        }
        assert_eq!(created.is_ok(), may_create, "{role:?}");
        let expected: Vec<_> = [by_alice].into_iter().chain(created.ok()).collect();
        let listed = world.annotations.list(&bob(), &document.id).await.unwrap();
        assert_eq!(listed, expected, "{role:?}");
    }
}

#[tokio::test]
async fn people_without_access_see_no_annotations() {
    let (world, _, document) = annotated_by(Role::Annotator).await;
    world.annotate(&bob(), &document).await.unwrap();
    let annotations = &world.annotations;
    let refused = annotations.list(&carol(), &document.id).await;
    assert_fails!(refused, NotAuthorized);
    let foreign = caller("mallory", "globex");
    assert_fails!(annotations.list(&foreign, &document.id).await, NotFound);
    assert_fails!(world.annotate(&foreign, &document).await, NotFound);

    world.documents.trash(&alice(), &document.id).await.unwrap();
    assert_fails!(annotations.list(&bob(), &document.id).await, NotFound);
}

/// Links work across organizations, as they do for comments.
#[tokio::test]
async fn a_link_gives_what_its_permission_includes() {
    let (world, _, document) = annotated_by(Role::Viewer).await;
    let guest = caller("mallory", "globex");
    for (permission, may_create) in [
        (SharePermission::Comment, false),
        (SharePermission::Edit, true),
    ] {
        let sharing = &world.sharing;
        let link = sharing
            .create_share_link(&alice(), &document.id, permission, None)
            .await
            .unwrap();
        sharing.open_share_link(&guest, &link.id).await.unwrap();
        world.annotations.list(&guest, &document.id).await.unwrap();
        let created = world.annotate(&guest, &document).await;
        assert_eq!(created.is_ok(), may_create, "{permission:?}");
    }
}

#[tokio::test]
async fn only_the_author_changes_an_annotation_while_they_may_annotate() {
    let (world, workspace, document) = annotated_by(Role::Annotator).await;
    let created = world.annotate(&bob(), &document).await.unwrap();
    let change = async |user: CallerContext, changes| {
        let annotations = &world.annotations;
        annotations
            .change(&user, &document.id, &created.id, changes)
            .await
    };
    let refused = change(alice(), recolour()).await;
    assert_fails!(refused, NotAuthorized);

    let changed = change(bob(), recolour()).await.unwrap();
    assert_eq!(changed.colour, AnnotationColour::Pink);
    assert_eq!(changed.note, created.note);
    let cleared = AnnotationChanges {
        note: Some(None),
        ..AnnotationChanges::default()
    };
    let cleared = change(bob(), cleared).await.unwrap();
    assert_eq!(cleared.note, None);
    assert_eq!(cleared.colour, AnnotationColour::Pink);

    world.join(&workspace, &bob(), Role::Commenter).await;
    let refused = change(bob(), recolour()).await;
    assert_fails!(refused, NotAuthorized);
}

#[tokio::test]
async fn the_author_or_an_owner_deletes() {
    let (world, workspace, document) = annotated_by(Role::Annotator).await;
    world.join(&workspace, &carol(), Role::Editor).await;
    let first = world.annotate(&bob(), &document).await.unwrap();
    let second = world.annotate(&bob(), &document).await.unwrap();
    let annotations = &world.annotations;
    let refused = annotations.delete(&carol(), &document.id, &first.id).await;
    assert_fails!(refused, NotAuthorized);
    annotations
        .delete(&alice(), &document.id, &first.id)
        .await
        .unwrap();

    // The author can still take back their words when they can only read.
    world.join(&workspace, &bob(), Role::Viewer).await;
    annotations
        .delete(&bob(), &document.id, &second.id)
        .await
        .unwrap();
    assert_eq!(world.annotation_count(&document).await, 0);
    let again = annotations.delete(&bob(), &document.id, &second.id).await;
    assert_fails!(again, NotFound);
}

#[tokio::test]
async fn annotations_are_found_only_through_their_document() {
    let (world, workspace, document) = annotated_by(Role::Annotator).await;
    let created = world.annotate(&bob(), &document).await.unwrap();
    let teamspace = world.teamspace(&workspace, "Other").await;
    let other = world.team_document(&teamspace, "Other").await;
    let annotations = &world.annotations;
    let changed = annotations
        .change(&bob(), &other.id, &created.id, recolour())
        .await;
    assert_fails!(changed, NotFound);
    let deleted = annotations.delete(&alice(), &other.id, &created.id).await;
    assert_fails!(deleted, NotFound);
    assert_eq!(world.annotation_count(&document).await, 1);
}

#[tokio::test]
async fn the_position_is_corrected_or_refused() {
    let (world, _, document) = annotated_by(Role::Annotator).await;
    let edited = json!({"text": "Look: the quick brown fox 🙂"});
    world
        .change(&alice(), &document, |engine, state| {
            engine.update_block(state, "b1", &edited)
        })
        .await
        .unwrap();
    let created = world.annotate(&bob(), &document).await.unwrap();
    let stored = &created.anchor;
    assert_eq!((stored.start, stored.end), (10, 15));
    assert_eq!(stored.prefix, "Look: the ");
    assert_eq!(stored.suffix, " brown fox 🙂");

    let table = json!({"id": "t1", "type": "table", "data": {"rows": [["quick"]]}});
    world.add_blocks(&document, &[table]).await;
    for gone in [
        anchor("b1", 4, "slow"),
        anchor("b9", 4, "quick"),
        anchor("t1", 0, "quick"),
    ] {
        let new = NewAnnotation {
            anchor: gone.clone(),
            ..highlight(0, "x")
        };
        let refused = world.annotations.create(&bob(), &document.id, new).await;
        assert_fails!(refused, Conflict);
        let moved = AnnotationChanges {
            anchor: Some(gone),
            ..AnnotationChanges::default()
        };
        let refused = world
            .annotations
            .change(&bob(), &document.id, &created.id, moved)
            .await;
        assert_fails!(refused, Conflict);
    }
    let listed = world.annotations.list(&bob(), &document.id).await.unwrap();
    assert_eq!(listed, [created]);
}

#[tokio::test]
async fn the_author_attaches_an_annotation_to_a_new_selection() {
    let (world, _, document) = annotated_by(Role::Annotator).await;
    let created = world.annotate(&bob(), &document).await.unwrap();
    let moved = AnnotationChanges {
        anchor: Some(anchor("b1", 16, "fox")),
        ..AnnotationChanges::default()
    };
    let changed = world
        .annotations
        .change(&bob(), &document.id, &created.id, moved)
        .await
        .unwrap();
    assert_eq!(changed.anchor.quote, "fox");
    assert_eq!(changed.anchor.prefix, "The quick brown ");
    assert_eq!(changed.note, created.note);
}

#[tokio::test]
async fn notes_selections_and_their_number_are_limited() {
    let (world, _, document) = annotated_by(Role::Annotator).await;
    let create = async |new| world.annotations.create(&bob(), &document.id, new).await;
    let long_note = NewAnnotation {
        note: Some("x".repeat(MAX_NOTE_BYTES + 1)),
        ..highlight(4, "quick")
    };
    assert_fails!(create(long_note).await, ValidationFailed);
    assert_fails!(create(highlight(4, "")).await, ValidationFailed);
    assert_eq!(world.annotation_count(&document).await, 0);

    let stored = world.annotate(&bob(), &document).await.unwrap();
    for number in 1..MAX_ANNOTATIONS_PER_DOCUMENT {
        let id = format!("copy-{number}");
        let copy = Annotation {
            id,
            ..stored.clone()
        };
        world.annotations.annotations.add(&copy).await.unwrap();
    }
    assert_fails!(create(highlight(4, "quick")).await, ValidationFailed);
    // Changing one is still possible.
    let changed = world
        .annotations
        .change(&bob(), &document.id, &stored.id, recolour())
        .await;
    assert!(changed.is_ok());
}

#[tokio::test]
async fn annotating_leaves_the_document_untouched() {
    let (world, _, document) = annotated_by(Role::Annotator).await;
    let id = &document.id;
    let updates = world.update_log.list_for_document(id).await.unwrap();
    let blocks = world.blocks(&document).await;
    let row = world.documents.get(&alice(), id).await.unwrap();

    let annotations = &world.annotations;
    let created = world.annotate(&bob(), &document).await.unwrap();
    annotations
        .change(&bob(), id, &created.id, recolour())
        .await
        .unwrap();
    annotations.delete(&bob(), id, &created.id).await.unwrap();

    let after = world.update_log.list_for_document(id).await.unwrap();
    assert_eq!(after, updates);
    assert_eq!(world.blocks(&document).await, blocks);
    assert_eq!(world.documents.get(&alice(), id).await.unwrap(), row);
    assert!(world.snapshot_rows.latest(id).await.unwrap().is_none());
}

#[tokio::test]
async fn open_editors_are_told_without_the_content() {
    let (world, _, document) = annotated_by(Role::Annotator).await;
    let id = &document.id;
    let bus = &world.realtime.bus;
    let mut messages = bus.subscribe(&peer_channel(id)).await.unwrap();
    let mut told = || {
        let message = messages.try_recv().unwrap();
        let (origin, frame) = message.split_at(ORIGIN_BYTES);
        assert_eq!(origin, [0; ORIGIN_BYTES]);
        assert_eq!(frame[0], FRAME_CONTROL);
        assert!(messages.try_recv().is_err(), "one message for each change");
        serde_json::from_slice::<Value>(&frame[1..]).unwrap()
    };
    let expected = json!({"type": "annotations_changed"});
    let annotations = &world.annotations;
    let created = world.annotate(&bob(), &document).await.unwrap();
    assert_eq!(told(), expected);
    annotations
        .change(&bob(), id, &created.id, recolour())
        .await
        .unwrap();
    assert_eq!(told(), expected);
    annotations.delete(&bob(), id, &created.id).await.unwrap();
    assert_eq!(told(), expected);
}
