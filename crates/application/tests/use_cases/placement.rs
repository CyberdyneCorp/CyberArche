//! Who may put documents and folders where, and what moves along.

use crate::world::*;
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_application::use_cases::documents::CreateDocument;
use cyberarche_application::use_cases::placement::Target;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::{Folder, MAX_DEPTH};
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::teamspaces::Teamspace;
use cyberarche_domain::workspaces::Workspace;

/// Alice's workspace with the teamspaces "One" and "Two".
struct Places {
    world: World,
    workspace: Workspace,
    one: Teamspace,
    two: Teamspace,
}

impl Places {
    async fn new() -> Self {
        let world = World::default();
        let workspace = world.workspace("WS").await;
        let one = world.teamspace(&workspace, "One").await;
        let two = world.teamspace(&workspace, "Two").await;
        Self {
            world,
            workspace,
            one,
            two,
        }
    }

    /// Bob and carol with a role in the workspace.
    async fn with_members(role: Role) -> Self {
        let places = Self::new().await;
        for member in [bob(), carol()] {
            places.world.join(&places.workspace, &member, role).await;
        }
        places
    }

    async fn folder(
        &self,
        caller: &CallerContext,
        name: &str,
        teamspace: Option<&Teamspace>,
        parent: Option<&Folder>,
    ) -> AppResult<Folder> {
        let teamspace = teamspace.map(|teamspace| teamspace.id.clone());
        let parent = parent.map(|parent| parent.id.clone());
        let folders = &self.world.folders;
        folders
            .create(caller, &self.workspace.id, name, teamspace, parent)
            .await
    }

    async fn team_folder(&self, name: &str) -> Folder {
        let folder = self.folder(&alice(), name, Some(&self.one), None).await;
        folder.unwrap()
    }

    async fn private_folder(&self, caller: &CallerContext, name: &str) -> Folder {
        self.folder(caller, name, None, None).await.unwrap()
    }

    fn new_document(&self, title: &str) -> CreateDocument {
        CreateDocument {
            workspace_id: self.workspace.id.clone(),
            title: title.to_owned(),
            parent_id: None,
            teamspace_id: None,
            folder_id: None,
        }
    }

    async fn create_in(
        &self,
        caller: &CallerContext,
        folder: &Folder,
        teamspace: Option<&Teamspace>,
    ) -> AppResult<Document> {
        let new = CreateDocument {
            folder_id: Some(folder.id.clone()),
            teamspace_id: teamspace.map(|teamspace| teamspace.id.clone()),
            ..self.new_document("In a folder")
        };
        self.world.documents.create(caller, new).await
    }

    async fn create_below(&self, caller: &CallerContext, parent: &Document) -> AppResult<Document> {
        let new = CreateDocument {
            parent_id: Some(parent.id.clone()),
            ..self.new_document("Below")
        };
        self.world.documents.create(caller, new).await
    }

    async fn place(
        &self,
        caller: &CallerContext,
        document: &Document,
        target: Target,
    ) -> AppResult<Document> {
        let documents = &self.world.documents;
        documents.place(caller, &document.id, &target).await
    }

    async fn move_below(
        &self,
        caller: &CallerContext,
        document: &Document,
        parent: &Document,
    ) -> AppResult<Document> {
        let (documents, parent) = (&self.world.documents, Some(parent.id.clone()));
        documents.move_to(caller, &document.id, parent, 0).await
    }

    async fn place_folder(
        &self,
        caller: &CallerContext,
        folder: &Folder,
        target: Target,
    ) -> AppResult<Folder> {
        self.world.folders.place(caller, &folder.id, &target).await
    }

    async fn stored(&self, id: &DocumentId) -> Document {
        let rows = &self.world.document_rows;
        rows.get(&alice().tenant_id, id).await.unwrap().unwrap()
    }

    async fn stored_folder(&self, id: &FolderId) -> Folder {
        let rows = &self.world.folder_rows;
        rows.get(&alice().tenant_id, id).await.unwrap().unwrap()
    }

    async fn can_view(&self, caller: &CallerContext, document: &Document) -> bool {
        let documents = &self.world.documents;
        documents.get(caller, &document.id).await.is_ok()
    }
}

fn into(folder: &Folder) -> Target {
    Target::Folder(folder.id.clone())
}

fn team(teamspace: &Teamspace) -> Target {
    Target::Teamspace(teamspace.id.clone())
}

fn place_of(document: &Document) -> (Option<&TeamspaceId>, Option<&FolderId>) {
    (document.teamspace_id.as_ref(), document.folder_id.as_ref())
}

#[tokio::test]
async fn a_document_is_created_in_a_folder_in_one_step() {
    let places = Places::new().await;
    let folder = places.team_folder("Box").await;
    let teamspaces = &places.world.teamspaces;
    for (member, role) in [(bob(), Role::Editor), (carol(), Role::Viewer)] {
        let added = teamspaces
            .add_member(&alice(), &places.one.id, member.user_id, role)
            .await;
        added.unwrap();
    }
    // Neither has a role in the workspace.
    let created = places.create_in(&bob(), &folder, None).await.unwrap();
    assert_eq!(place_of(&created), (Some(&places.one.id), Some(&folder.id)));
    let refused = places.create_in(&carol(), &folder, None).await;
    assert_fails!(refused, NotAuthorized);

    let same = places.create_in(&bob(), &folder, Some(&places.one)).await;
    assert_eq!(same.unwrap().folder_id, Some(folder.id.clone()));
    let other = places.create_in(&alice(), &folder, Some(&places.two)).await;
    assert_fails!(other, ValidationFailed);
}

#[tokio::test]
async fn a_document_is_not_created_in_a_folder_that_is_hidden_or_elsewhere() {
    let places = Places::with_members(Role::Editor).await;
    let hidden = places.private_folder(&alice(), "Hidden").await;
    let refused = places.create_in(&bob(), &hidden, None).await;
    assert_fails!(refused, NotFound);
    let new = CreateDocument {
        workspace_id: places.world.workspace("Elsewhere").await.id,
        folder_id: Some(hidden.id.clone()),
        ..places.new_document("Lost")
    };
    let refused = places.world.documents.create(&alice(), new).await;
    assert_fails!(refused, ValidationFailed);
}

#[tokio::test]
async fn a_sub_document_is_created_where_its_parent_is() {
    let places = Places::with_members(Role::Editor).await;
    let folder = places.team_folder("Box").await;
    let parent = places.create_in(&alice(), &folder, None).await.unwrap();
    let child = places.create_below(&bob(), &parent).await.unwrap();
    assert_eq!(place_of(&child), place_of(&parent));
    assert_eq!(child.parent_id, Some(parent.id.clone()));

    let below = |teamspace: Option<&Teamspace>, folder: Option<&Folder>| CreateDocument {
        parent_id: Some(parent.id.clone()),
        teamspace_id: teamspace.map(|teamspace| teamspace.id.clone()),
        folder_id: folder.map(|folder| folder.id.clone()),
        ..places.new_document("Below")
    };
    let documents = &places.world.documents;
    let same = below(Some(&places.one), Some(&folder));
    documents.create(&bob(), same).await.unwrap();
    let other = below(Some(&places.two), None);
    assert_fails!(documents.create(&bob(), other).await, ValidationFailed);
    let other = places.team_folder("Other").await;
    let other = below(None, Some(&other));
    assert_fails!(documents.create(&bob(), other).await, ValidationFailed);
}

/// Regression: the parent of a new document was not checked.
#[tokio::test]
async fn a_sub_document_needs_write_on_its_parent() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let private = world.document(&places.workspace, "Private").await;
    let hidden = places.create_below(&bob(), &private).await;
    assert_fails!(hidden, NotFound);

    // It would belong to alice, so writing on the parent alone is not enough.
    world.grant(&private, &bob(), Role::Editor).await;
    let refused = places.create_below(&bob(), &private).await;
    assert_fails!(refused, NotAuthorized);
    world.grant(&private, &bob(), Role::Owner).await;
    let created = places.create_below(&bob(), &private).await.unwrap();
    assert_eq!(created.owner_id, alice().user_id);
    assert_eq!(created.created_by, bob().user_id);

    let open = world.team_document(&places.one, "Open").await;
    world.join(&places.workspace, &carol(), Role::Viewer).await;
    let refused = places.create_below(&carol(), &open).await;
    assert_fails!(refused, NotAuthorized);
    world.documents.trash(&alice(), &open.id).await.unwrap();
    let refused = places.create_below(&alice(), &open).await;
    assert_fails!(refused, NotFound);
}

/// Regression: the new parent was not checked.
#[tokio::test]
async fn a_document_is_moved_only_below_a_parent_with_write() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let document = world.team_document(&places.one, "Doc").await;
    let private = world.document(&places.workspace, "Private").await;
    let hidden = places.move_below(&bob(), &document, &private).await;
    assert_fails!(hidden, NotFound);
    world.grant(&private, &bob(), Role::Viewer).await;
    let refused = places.move_below(&bob(), &document, &private).await;
    assert_fails!(refused, NotAuthorized);

    let elsewhere = world.workspace("Elsewhere").await;
    let foreign = world.document(&elsewhere, "Foreign").await;
    let refused = places.move_below(&alice(), &document, &foreign).await;
    assert_fails!(refused, ValidationFailed);
    assert_eq!(places.stored(&document.id).await, document);
}

#[tokio::test]
async fn a_document_moved_below_a_parent_goes_to_its_container() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let folder = places.team_folder("Box").await;
    let parent = places.create_in(&alice(), &folder, None).await.unwrap();
    let document = world.team_document(&places.one, "Doc").await;
    // Within the teamspace an editor may do this.
    let moved = places.move_below(&bob(), &document, &parent).await.unwrap();
    assert_eq!(place_of(&moved), place_of(&parent));

    // Out of the teamspace it takes an owner.
    let other = world.team_document(&places.two, "Other").await;
    let refused = places.move_below(&bob(), &moved, &other).await;
    assert_fails!(refused, NotAuthorized);
    let moved = places.move_below(&alice(), &moved, &other).await.unwrap();
    assert_eq!(place_of(&moved), (Some(&places.two.id), None));
}

#[tokio::test]
async fn sorting_or_detaching_a_document_keeps_its_container() {
    let places = Places::new().await;
    let world = &places.world;
    let parent = world.team_document(&places.one, "Parent").await;
    let child = world.child(&parent, "Child").await;
    let folder = places.private_folder(&alice(), "Mine").await;
    let filed = places.place(&alice(), &child, into(&folder)).await.unwrap();
    assert_eq!(filed.parent_id, Some(parent.id.clone()));

    let sorted = places.move_below(&alice(), &filed, &parent).await.unwrap();
    assert_eq!(place_of(&sorted), (None, Some(&folder.id)));
    let detached = world.documents.move_to(&alice(), &child.id, None, 0).await;
    let detached = detached.unwrap();
    assert_eq!(detached.parent_id, None);
    assert_eq!(place_of(&detached), (None, Some(&folder.id)));
}

#[tokio::test]
async fn a_share_of_one_document_does_not_allow_moving_it() {
    let places = Places::with_members(Role::Viewer).await;
    let world = &places.world;
    let folder = places.team_folder("Box").await;
    let document = world.team_document(&places.one, "Doc").await;
    let parent = world.team_document(&places.one, "Parent").await;
    world.grant(&document, &bob(), Role::Editor).await;
    world.grant(&parent, &bob(), Role::Editor).await;
    world.edit(&bob(), &document).await.unwrap();
    // Also not within the teamspace, where bob may only read.
    for target in [into(&folder), team(&places.one), Target::PrivateSpace] {
        let refused = places.place(&bob(), &document, target).await;
        assert_fails!(refused, NotAuthorized);
    }
    let refused = places.move_below(&bob(), &document, &parent).await;
    assert_fails!(refused, NotAuthorized);
    let refused = world.documents.move_to(&bob(), &document.id, None, 0).await;
    assert_fails!(refused, NotAuthorized);
}

#[tokio::test]
async fn only_an_owner_moves_a_document_out_of_its_teamspace() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let folder = places.team_folder("Box").await;
    let mine = places.private_folder(&bob(), "Bob's").await;
    let document = places.create_in(&alice(), &folder, None).await.unwrap();
    for target in [team(&places.two), into(&mine), Target::PrivateSpace] {
        let refused = places.place(&bob(), &document, target).await;
        assert_fails!(refused, NotAuthorized);
    }
    let out_of_the_folder = places.place(&bob(), &document, team(&places.one)).await;
    assert_eq!(out_of_the_folder.unwrap().folder_id, None);

    world.grant(&document, &bob(), Role::Owner).await;
    let moved = places.place(&bob(), &document, Target::PrivateSpace).await;
    let moved = moved.unwrap();
    assert_eq!(place_of(&moved), (None, None));
    assert_eq!(moved.owner_id, bob().user_id);
    assert_eq!(moved.created_by, alice().user_id);
    assert!(places.can_view(&bob(), &document).await);
    assert!(!places.can_view(&carol(), &document).await);
    assert!(!places.can_view(&alice(), &document).await);
    let private = world
        .documents
        .list_private(&bob(), &places.workspace.id)
        .await;
    assert_eq!(ids(&private.unwrap()), [&document.id]);
}

#[tokio::test]
async fn only_workspace_members_have_a_private_space() {
    let places = Places::new().await;
    let world = &places.world;
    let document = world.team_document(&places.one, "Doc").await;
    let added = world
        .teamspaces
        .add_member(&alice(), &places.one.id, bob().user_id, Role::Owner)
        .await;
    added.unwrap();
    let refused = places.place(&bob(), &document, Target::PrivateSpace).await;
    assert_fails!(refused, NotAuthorized);
    // Viewers cannot create documents there, but keep their own in it.
    world.join(&places.workspace, &bob(), Role::Viewer).await;
    let new = places.new_document("New");
    assert_fails!(world.documents.create(&bob(), new).await, NotAuthorized);
    let moved = places.place(&bob(), &document, Target::PrivateSpace).await;
    assert_eq!(moved.unwrap().owner_id, bob().user_id);
}

#[tokio::test]
async fn sub_documents_in_the_same_container_follow() {
    let places = Places::new().await;
    let world = &places.world;
    let folder = places.private_folder(&alice(), "Box").await;
    let other = places.private_folder(&alice(), "Other").await;
    let parent = places.create_in(&alice(), &folder, None).await.unwrap();
    let child = world.child(&parent, "Child").await;
    let trashed = world.child(&child, "Trashed").await;
    world.documents.trash(&alice(), &trashed.id).await.unwrap();
    let elsewhere = world.child(&parent, "Elsewhere").await;
    let filed = places.place(&alice(), &elsewhere, into(&other)).await;
    filed.unwrap();

    let moved = places.place(&alice(), &parent, team(&places.one)).await;
    moved.unwrap();

    for id in [&parent.id, &child.id, &trashed.id] {
        assert_eq!(
            place_of(&places.stored(id).await),
            (Some(&places.one.id), None)
        );
    }
    let stayed = places.stored(&elsewhere.id).await;
    assert_eq!(place_of(&stayed), (None, Some(&other.id)));
    assert_eq!(stayed.parent_id, Some(parent.id));
}

/// Authorship does not matter once an item belongs to someone else.
#[tokio::test]
async fn private_items_are_judged_by_their_owner() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let mine = places.private_folder(&alice(), "Mine").await;
    let folder = Folder {
        created_by: bob().user_id,
        ..mine
    };
    world.folder_rows.add(&folder).await.unwrap();
    let document = places.create_in(&alice(), &folder, None).await.unwrap();
    let document = Document {
        created_by: bob().user_id,
        ..document
    };
    world.document_rows.add(&document).await.unwrap();

    assert!(places.can_view(&alice(), &document).await);
    assert!(!places.can_view(&bob(), &document).await);
    let workspace = &places.workspace.id;
    let folders = async |caller| {
        let folders = world.folders.list_for_workspace(&caller, workspace).await;
        folders.unwrap().len()
    };
    assert_eq!((folders(alice()).await, folders(bob()).await), (1, 0));
    assert_fails!(places.create_in(&bob(), &folder, None).await, NotFound);

    // The documents of a deleted folder stay with the owner.
    world.folders.delete(&alice(), &folder.id).await.unwrap();
    let trash = async |caller| {
        let trash = world.documents.list_trashed(&caller, workspace).await;
        trash.unwrap()
    };
    assert_eq!(ids(&trash(alice()).await), [&document.id]);
    assert!(trash(bob()).await.is_empty());
}

#[tokio::test]
async fn a_share_of_a_document_does_not_allow_purging_it() {
    let places = Places::with_members(Role::Viewer).await;
    let world = &places.world;
    let first = world.team_document(&places.one, "First").await;
    let owned = world.team_document(&places.one, "Owned").await;
    for (document, role) in [(&first, Role::Editor), (&owned, Role::Owner)] {
        world.grant(document, &bob(), role).await;
        world.documents.trash(&bob(), &document.id).await.unwrap();
    }
    let purge = async |caller: CallerContext, document: &Document| {
        world.documents.purge(&caller, &document.id).await
    };
    assert_fails!(purge(bob(), &first).await, NotAuthorized);
    assert!(places.stored(&first.id).await.trashed);
    purge(bob(), &owned).await.unwrap();
    world.join(&places.workspace, &carol(), Role::Editor).await;
    purge(carol(), &first).await.unwrap();
}

/// Regression: naming only a parent folder skipped the check of its teamspace.
#[tokio::test]
async fn a_folder_needs_write_on_what_contains_it() {
    let places = Places::with_members(Role::Viewer).await;
    let outer = places.team_folder("Outer").await;
    let refused = places.folder(&bob(), "Inner", None, Some(&outer)).await;
    assert_fails!(refused, NotAuthorized);
    let hidden = places.private_folder(&alice(), "Hidden").await;
    let refused = places.folder(&bob(), "Inner", None, Some(&hidden)).await;
    assert_fails!(refused, NotFound);
    let mismatch = places
        .folder(&alice(), "Inner", Some(&places.two), Some(&outer))
        .await;
    assert_fails!(mismatch, ValidationFailed);
    let elsewhere = places.world.workspace("Elsewhere").await;
    let folders = &places.world.folders;
    let parent = Some(outer.id.clone());
    let refused = folders
        .create(&alice(), &elsewhere.id, "Inner", None, parent)
        .await;
    assert_fails!(refused, ValidationFailed);

    let deleted = folders.delete(&bob(), &outer.id).await;
    assert_fails!(deleted, NotAuthorized);
    assert_fails!(folders.delete(&bob(), &hidden.id).await, NotFound);
}

#[tokio::test]
async fn a_folder_moves_with_everything_inside() {
    let places = Places::with_members(Role::Editor).await;
    let outer = places.private_folder(&alice(), "Outer").await;
    let inner = places.folder(&alice(), "Inner", None, Some(&outer)).await;
    let inner = inner.unwrap();
    let document = places.create_in(&alice(), &inner, None).await.unwrap();
    places
        .world
        .grant(&document, &carol(), Role::Commenter)
        .await;
    assert!(!places.can_view(&bob(), &document).await);

    let moved = places
        .place_folder(&alice(), &outer, team(&places.one))
        .await;
    let moved = moved.unwrap();
    assert_eq!(moved.teamspace_id, Some(places.one.id.clone()));
    let stored = places.stored_folder(&inner.id).await;
    assert_eq!(stored.teamspace_id, Some(places.one.id.clone()));
    assert_eq!(stored.parent_folder_id, Some(outer.id.clone()));
    let stored = places.stored(&document.id).await;
    assert_eq!(place_of(&stored), (Some(&places.one.id), Some(&inner.id)));
    assert!(places.can_view(&bob(), &document).await);

    // Taken back, only the grant is left.
    let private = places
        .place_folder(&alice(), &outer, Target::PrivateSpace)
        .await;
    private.unwrap();
    assert!(!places.can_view(&bob(), &document).await);
    assert!(places.can_view(&carol(), &document).await);
}

#[tokio::test]
async fn folders_move_under_the_rules_for_documents() {
    let places = Places::with_members(Role::Editor).await;
    let first = places.team_folder("First").await;
    let second = places.team_folder("Second").await;
    let hidden = places.private_folder(&alice(), "Hidden").await;
    for target in [team(&places.two), Target::PrivateSpace] {
        let refused = places.place_folder(&bob(), &first, target).await;
        assert_fails!(refused, NotAuthorized);
    }
    let refused = places.place_folder(&bob(), &first, into(&hidden)).await;
    assert_fails!(refused, NotFound);
    let refused = places
        .place_folder(&bob(), &hidden, team(&places.one))
        .await;
    assert_fails!(refused, NotFound);
    let moved = places.place_folder(&bob(), &first, into(&second)).await;
    assert_eq!(moved.unwrap().parent_folder_id, Some(second.id));

    let elsewhere = places.world.workspace("Elsewhere").await;
    let teamspace = places.world.teamspace(&elsewhere, "Far").await;
    let refused = places
        .place_folder(&alice(), &first, team(&teamspace))
        .await;
    assert_fails!(refused, ValidationFailed);
}

#[tokio::test]
async fn a_folder_is_not_moved_into_itself() {
    let places = Places::new().await;
    let outer = places.team_folder("Outer").await;
    let inner = places.folder(&alice(), "Inner", None, Some(&outer)).await;
    let inner = inner.unwrap();
    for target in [&outer, &inner] {
        let refused = places.place_folder(&alice(), &outer, into(target)).await;
        assert_fails!(refused, ValidationFailed);
    }
    assert_eq!(places.stored_folder(&outer.id).await, outer);
}

#[tokio::test]
async fn folders_nest_ten_levels_deep() {
    let places = Places::new().await;
    let mut chain = vec![places.private_folder(&alice(), "1").await];
    for level in 2..=MAX_DEPTH {
        let name = level.to_string();
        let next = places.folder(&alice(), &name, None, chain.last()).await;
        chain.push(next.unwrap());
    }
    let too_deep = places.folder(&alice(), "11", None, chain.last()).await;
    assert_fails!(too_deep, ValidationFailed);

    let pair = places.private_folder(&alice(), "Pair").await;
    let nested = places.folder(&alice(), "Nested", None, Some(&pair)).await;
    nested.unwrap();
    let refused = places.place_folder(&alice(), &pair, into(&chain[8])).await;
    assert_fails!(refused, ValidationFailed);
    assert_eq!(places.stored_folder(&pair.id).await, pair);
    let fits = places.place_folder(&alice(), &pair, into(&chain[7])).await;
    assert_eq!(fits.unwrap().parent_folder_id, Some(chain[7].id.clone()));
}

/// Regression: a restored document had lost its parent.
#[tokio::test]
async fn documents_of_a_deleted_folder_are_restored_below_their_parents() {
    let places = Places::new().await;
    let world = &places.world;
    let folder = places.team_folder("Box").await;
    let parent = places.create_in(&alice(), &folder, None).await.unwrap();
    let child = world.child(&parent, "Child").await;
    world.folders.delete(&alice(), &folder.id).await.unwrap();
    for document in [&parent, &child] {
        let restored = world.documents.restore(&alice(), &document.id).await;
        let restored = restored.unwrap();
        assert_eq!(place_of(&restored), (Some(&places.one.id), None));
        assert_eq!(restored.parent_id, document.parent_id);
    }
}

/// Regression: whoever could purge a document also deleted what others had below it.
#[tokio::test]
async fn purging_a_document_spares_the_private_documents_below_it() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let parent = world.team_document(&places.one, "Parent").await;
    let private = world.child(&parent, "Private").await;
    let child = world.child(&parent, "Child").await;
    let moved = places.place(&alice(), &private, Target::PrivateSpace).await;
    moved.unwrap();
    assert!(!places.can_view(&bob(), &private).await);

    world.documents.trash(&bob(), &parent.id).await.unwrap();
    let purged = world.documents.purge(&bob(), &parent.id).await.unwrap();
    assert_eq!(purged, [parent.id, child.id]);
    let kept = world.documents.get(&alice(), &private.id).await.unwrap();
    assert_eq!(kept.parent_id, None);
}

/// Regression: a document below one that is elsewhere was in no list of its owner.
#[tokio::test]
async fn the_private_space_lists_documents_below_those_of_other_places() {
    let places = Places::with_members(Role::Editor).await;
    let world = &places.world;
    let parent = world.document(&places.workspace, "Alice's").await;
    let given = world.child(&parent, "Given").await;
    let team = world.team_document(&places.one, "Team").await;
    let taken = world.child(&team, "Taken").await;
    for document in [&given, &taken] {
        world.grant(document, &bob(), Role::Owner).await;
        let moved = places.place(&bob(), document, Target::PrivateSpace).await;
        assert_eq!(moved.unwrap().parent_id, document.parent_id);
    }
    let below = world
        .documents
        .create(
            &bob(),
            CreateDocument {
                parent_id: Some(given.id.clone()),
                ..places.new_document("Below")
            },
        )
        .await
        .unwrap();
    let private = async |caller| {
        let workspace = &places.workspace.id;
        let listed = world.documents.list_private(&caller, workspace).await;
        let mut titles: Vec<_> = listed.unwrap().into_iter().map(|d| d.title).collect();
        titles.sort();
        titles
    };
    // The one below another of them is found there.
    assert_eq!(below.owner_id, bob().user_id);
    assert_eq!(private(bob()).await, ["Given", "Taken"]);
    assert_eq!(private(alice()).await, ["Alice's"]);
}
