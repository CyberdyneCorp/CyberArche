use crate::world::*;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::documents::PathCrumb;
use cyberarche_application::use_cases::snapshots::NewSnapshot;
use cyberarche_domain::blocks::validate_block_type;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::memberships::Role;

fn labels(crumbs: &[PathCrumb]) -> Vec<(&str, &str)> {
    crumbs
        .iter()
        .map(|crumb| (crumb.kind, crumb.label.as_str()))
        .collect()
}

#[tokio::test]
async fn nested_document_inherits_workspace_and_ordering() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let parent = world.document(&workspace, "Parent").await;
    let a = world.child(&parent, "A").await;
    let b = world.child(&parent, "B").await;
    assert_eq!(a.workspace_id, workspace.id);
    let children = world
        .documents
        .children(&alice(), &workspace.id, Some(&parent.id))
        .await;
    assert_eq!(ids(&children.unwrap()), [&a.id, &b.id]);
}

#[tokio::test]
async fn reorder_children_persists_new_order() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.document(&workspace, "one").await;
    world.document(&workspace, "two").await;
    let three = world.document(&workspace, "three").await;
    world
        .documents
        .move_to(&alice(), &three.id, None, 0)
        .await
        .unwrap();
    let children = world
        .documents
        .children(&alice(), &workspace.id, None)
        .await
        .unwrap();
    assert_eq!(titles(&children), ["three", "one", "two"]);
    assert_eq!(
        children.iter().map(|d| d.position).collect::<Vec<_>>(),
        [0, 1, 2]
    );
}

#[tokio::test]
async fn documents_are_tenant_isolated() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Secret").await;
    assert_fails!(
        world.documents.get(&bob_other_tenant(), &document.id).await,
        NotFound
    );
}

#[tokio::test]
async fn trash_then_restore_returns_to_previous_parent() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let parent = world.document(&workspace, "Parent").await;
    let child = world.child(&parent, "Child").await;
    world.documents.trash(&alice(), &child.id).await.unwrap();
    assert_fails!(world.documents.get(&alice(), &child.id).await, NotFound);
    let trashed = world
        .documents
        .list_trashed(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(ids(&trashed), [&child.id]);
    let restored = world.documents.restore(&alice(), &child.id).await.unwrap();
    assert!(!restored.trashed);
    assert_eq!(restored.parent_id, Some(parent.id));
}

#[tokio::test]
async fn cannot_move_document_under_its_own_descendant() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let root = world.document(&workspace, "root").await;
    let child = world.child(&root, "child").await;
    let grandchild = world.child(&child, "grandchild").await;
    for below in [child, grandchild] {
        let result = world
            .documents
            .move_to(&alice(), &root.id, Some(below.id), 0)
            .await;
        assert_fails!(result, ValidationFailed);
    }
}

#[test]
fn unknown_block_type_is_rejected() {
    assert!(validate_block_type("hologram").is_err());
    for known in ["latex", "excalidraw", "database"] {
        assert!(validate_block_type(known).is_ok(), "{known}");
    }
}

#[tokio::test]
async fn purge_removes_a_trashed_document_permanently() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Doomed").await;
    world.documents.trash(&alice(), &document.id).await.unwrap();
    let purged = world.documents.purge(&alice(), &document.id).await.unwrap();
    assert_eq!(purged, std::slice::from_ref(&document.id));
    assert!(
        world
            .documents
            .list_trashed(&alice(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_fails!(
        world.documents.restore(&alice(), &document.id).await,
        NotFound
    );
}

#[tokio::test]
async fn purge_cascades_to_the_subtree_and_owned_data() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let parent = world.document(&workspace, "Parent").await;
    let child = world.child(&parent, "Child").await;
    world
        .snapshots
        .record(&alice(), &parent.id, NewSnapshot::default())
        .await
        .unwrap();
    world.add_blocks(&child, &[paragraph("b1", "x")]).await;
    world
        .sharing
        .add_comment(&alice(), &child.id, "b1", "hi")
        .await
        .unwrap();

    world.documents.trash(&alice(), &parent.id).await.unwrap();
    let purged = world.documents.purge(&alice(), &parent.id).await.unwrap();

    assert_eq!(purged, [parent.id.clone(), child.id.clone()]);
    assert_fails!(world.documents.get(&alice(), &child.id).await, NotFound);
    assert_fails!(world.snapshots.list(&alice(), &parent.id).await, NotFound);
    assert_fails!(
        world.sharing.list_comments(&alice(), &child.id).await,
        NotFound
    );
}

#[tokio::test]
async fn a_live_document_cannot_be_purged() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Alive").await;
    assert_fails!(
        world.documents.purge(&alice(), &document.id).await,
        ValidationFailed
    );
    assert_eq!(
        world
            .documents
            .get(&alice(), &document.id)
            .await
            .unwrap()
            .id,
        document.id
    );
}

#[tokio::test]
async fn purge_requires_edit_permission() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Shared").await;
    world.documents.trash(&alice(), &document.id).await.unwrap();
    world.invite(&workspace, &bob(), Role::Commenter).await;
    assert_fails!(
        world.documents.purge(&bob(), &document.id).await,
        NotAuthorized
    );
    assert!(
        !world
            .documents
            .restore(&alice(), &document.id)
            .await
            .unwrap()
            .trashed
    );
}

#[tokio::test]
async fn path_of_a_nested_document_is_ordered_with_labels() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let team = world.teamspace(&workspace, "Team").await;
    let folders = &world.folders;
    let outer = folders
        .create(
            &alice(),
            &workspace.id,
            "Outer",
            Some(team.id.clone()),
            None,
        )
        .await;
    let outer = Some(outer.unwrap().id);
    let inner = folders
        .create(&alice(), &workspace.id, "Inner", None, outer)
        .await
        .unwrap();
    let parent = world.team_document(&team, "Parent").await;
    let (parent_id, team_id) = (Some(parent.id), Some(team.id.clone()));
    let child = world
        .document_in(&workspace.id, "Child", parent_id, team_id)
        .await
        .unwrap();
    world
        .documents
        .place_in_folder(&alice(), &child.id, &inner.id)
        .await
        .unwrap();

    let crumbs = world.documents.path(&alice(), &child.id).await.unwrap();

    let expected = [
        ("workspace", "Docs"),
        ("teamspace", "Team"),
        ("folder", "Outer"),
        ("folder", "Inner"),
        ("document", "Parent"),
        ("document", "Child"),
    ];
    assert_eq!(labels(&crumbs), expected);
    assert_eq!(crumbs[0].id, workspace.id.0);
    assert_eq!(crumbs[1].id, team.id.0);
    assert_eq!(crumbs[5].id, child.id.0);
}

#[tokio::test]
async fn path_of_a_root_document_is_workspace_then_self() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Solo").await;
    let crumbs = world.documents.path(&alice(), &document.id).await.unwrap();
    assert_eq!(
        labels(&crumbs),
        [("workspace", "Docs"), ("document", "Solo")]
    );
    assert_eq!(
        [&crumbs[0].id, &crumbs[1].id],
        [&workspace.id.0, &document.id.0]
    );
}

#[tokio::test]
async fn path_includes_ancestor_documents_without_teamspace_or_folder() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let top = world.document(&workspace, "Top").await;
    let mid = world.child(&top, "Mid").await;
    let leaf = world.child(&mid, "Leaf").await;
    let crumbs = world.documents.path(&alice(), &leaf.id).await.unwrap();
    let expected = [
        ("workspace", "Docs"),
        ("document", "Top"),
        ("document", "Mid"),
        ("document", "Leaf"),
    ];
    assert_eq!(labels(&crumbs), expected);
}

#[tokio::test]
async fn path_requires_view_access() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let document = world.document(&workspace, "Private").await;
    assert_fails!(
        world.documents.path(&bob(), &document.id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn path_of_unknown_document_is_not_found() {
    let world = World::default();
    assert_fails!(
        world.documents.path(&alice(), &"ghost".into()).await,
        NotFound
    );
}

/// Stores a document whose parent makes a cycle, which no use case would build.
async fn corrupt_parent(world: &World, document: &Document, parent: &Document) {
    let parent_id = Some(parent.id.clone());
    world
        .document_rows
        .update(&Document {
            parent_id,
            ..document.clone()
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn document_ancestor_walk_terminates_on_a_cycle() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let a = world.document(&workspace, "a").await;
    let b = world.child(&a, "b").await;
    corrupt_parent(&world, &a, &b).await;
    let crumbs = world.documents.path(&alice(), &a.id).await.unwrap();
    assert_eq!(
        labels(&crumbs),
        [("workspace", "Docs"), ("document", "b"), ("document", "a")]
    );
}

#[tokio::test]
async fn moving_under_a_parent_cycle_terminates() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let a = world.document(&workspace, "a").await;
    let b = world.child(&a, "b").await;
    corrupt_parent(&world, &a, &b).await;
    let other = world.document(&workspace, "other").await;
    let moved = world
        .documents
        .move_to(&alice(), &other.id, Some(b.id.clone()), 0)
        .await;
    assert_eq!(moved.unwrap().parent_id, Some(b.id));
}

#[tokio::test]
async fn folder_chain_terminates_at_the_depth_cap_on_a_cycle() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    for (id, parent) in [("f1", "f2"), ("f2", "f1")] {
        let folder = Folder {
            id: id.into(),
            workspace_id: workspace.id.clone(),
            tenant_id: alice().tenant_id,
            name: id.to_owned(),
            created_by: alice().user_id,
            created_at: world.clock.now(),
            teamspace_id: None,
            parent_folder_id: Some(parent.into()),
            owner_id: alice().user_id,
        };
        world.folder_rows.add(&folder).await.unwrap();
    }
    let document = world.document(&workspace, "Doc").await;
    world
        .documents
        .place_in_folder(&alice(), &document.id, &"f1".into())
        .await
        .unwrap();
    let crumbs = world.documents.path(&alice(), &document.id).await.unwrap();
    assert_eq!(
        crumbs.iter().filter(|crumb| crumb.kind == "folder").count(),
        50
    );
}

/// Regression: other members saw private documents in both lists.
#[tokio::test]
async fn children_and_trash_hide_documents_the_caller_cannot_view() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let team = world.teamspace(&workspace, "Team").await;
    let private = world.document(&workspace, "Private").await;
    let granted = world.document(&workspace, "Granted").await;
    let open = world.team_document(&team, "Open").await;
    let child = world.child(&open, "Private child").await;
    let private_child = world.documents.move_to_private(&alice(), &child.id).await;
    private_child.unwrap();
    world.invite(&workspace, &bob(), Role::Editor).await;
    world.grant(&granted, &bob(), Role::Viewer).await;

    let documents = &world.documents;
    let children = async |caller, parent| {
        let children = documents.children(&caller, &workspace.id, parent).await;
        children.unwrap()
    };
    assert_eq!(titles(&children(bob(), None).await), ["Granted", "Open"]);
    assert!(children(bob(), Some(&open.id)).await.is_empty());
    let all = children(alice(), None).await;
    assert_eq!(titles(&all), ["Private", "Granted", "Open"]);

    for document in [&private, &granted, &open] {
        documents.trash(&alice(), &document.id).await.unwrap();
    }
    let trashed = async |caller| {
        let trashed = documents.list_trashed(&caller, &workspace.id).await;
        trashed.unwrap()
    };
    assert_eq!(titles(&trashed(bob()).await), ["Granted", "Open"]);
    assert_eq!(trashed(alice()).await.len(), 3);
}

/// Positions count every sibling, also those that the caller cannot see.
#[tokio::test]
async fn hidden_siblings_keep_their_positions() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let team = world.teamspace(&workspace, "Team").await;
    world.document(&workspace, "Private").await;
    let open = world.team_document(&team, "Open").await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    assert_eq!(open.position, 1);
    let moved = world.documents.move_to(&bob(), &open.id, None, 0).await;
    moved.unwrap();
    let children = world
        .documents
        .children(&alice(), &workspace.id, None)
        .await
        .unwrap();
    assert_eq!(titles(&children), ["Open", "Private"]);
    assert_eq!(children[1].position, 1);
}

/// Regression: an ancestor or folder the caller may not view was named.
#[tokio::test]
async fn path_leaves_out_what_the_caller_may_not_view() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let folders = &world.folders;
    let folder = folders
        .create(&alice(), &workspace.id, "Secret folder", None, None)
        .await
        .unwrap();
    let top = world.document(&workspace, "Open top").await;
    let parent = world.child(&top, "Secret parent").await;
    let child = world.child(&parent, "Child").await;
    let documents = &world.documents;
    documents
        .place_in_folder(&alice(), &child.id, &folder.id)
        .await
        .unwrap();
    for shared in [&top, &child] {
        world.grant(shared, &bob(), Role::Viewer).await;
    }
    let crumbs = documents.path(&bob(), &child.id).await.unwrap();
    // The workspace neither, since bob has no role in it.
    let expected = [("document", "Open top"), ("document", "Child")];
    assert_eq!(labels(&crumbs), expected);
    let all = documents.path(&alice(), &child.id).await.unwrap();
    assert_eq!(all.len(), 5);
}

/// Regression: a page of twice its size was asked for, so more hidden matches than
/// that left it short or empty.
#[tokio::test]
async fn title_search_fills_its_page_past_hidden_matches() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let teamspace = world.teamspace(&workspace, "Team").await;
    world.invite(&workspace, &bob(), Role::Viewer).await;
    // Private to alice, and before the others in the order of titles.
    for n in 0..450 {
        world.document(&workspace, &format!("Plan A{n}")).await;
    }
    for title in ["Plan B1", "Plan B2", "Plan B3"] {
        world.team_document(&teamspace, title).await;
    }
    let search = async |limit| {
        let found = world.documents.search(&bob(), "plan", limit).await;
        found.unwrap()
    };
    assert_eq!(titles(&search(2).await), ["Plan B1", "Plan B2"]);
    assert_eq!(search(20).await.len(), 3);
    assert!(search(0).await.is_empty());
}

#[tokio::test]
async fn title_search_gives_up_after_a_thousand_candidates() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let teamspace = world.teamspace(&workspace, "Team").await;
    world.invite(&workspace, &bob(), Role::Viewer).await;
    for n in 0..1_000 {
        world.document(&workspace, &format!("Plan A{n}")).await;
    }
    world.team_document(&teamspace, "Plan B").await;
    let found = world.documents.search(&bob(), "plan", 5).await.unwrap();
    assert!(found.is_empty());
}
