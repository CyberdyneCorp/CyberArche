//! Folder grants: what they reach, who gives them and where they end.

use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::access_list::PersonAccess;
use cyberarche_application::use_cases::documents::CreateDocument;
use cyberarche_application::use_cases::placement::Target;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::memberships::{FolderGrant, Role};
use cyberarche_domain::sharing::SharePermission;
use cyberarche_domain::workspaces::Workspace;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage";

/// Alice's private folder "Outer" with "Inner" in it and a document in that one.
struct Shared {
    world: World,
    workspace: Workspace,
    outer: Folder,
    inner: Folder,
    document: Document,
}

impl Shared {
    async fn new() -> Self {
        let world = World::default();
        let workspace = world.workspace("WS").await;
        let outer = folder(&world, &workspace, "Outer", None).await;
        let inner = folder(&world, &workspace, "Inner", Some(&outer)).await;
        let document = create(&world, &alice(), &inner, "Doc").await.unwrap();
        Self {
            world,
            workspace,
            outer,
            inner,
            document,
        }
    }

    async fn with(role: Role) -> Self {
        let shared = Self::new().await;
        shared.share(&shared.outer, &bob(), role).await.unwrap();
        shared
    }

    async fn share(
        &self,
        folder: &Folder,
        user: &CallerContext,
        role: Role,
    ) -> AppResult<FolderGrant> {
        let sharing = &self.world.folder_sharing;
        let user = user.user_id.clone();
        sharing.grant(&alice(), &folder.id, user, role).await
    }

    async fn unshare(&self, folder: &Folder, user: &CallerContext) {
        let sharing = &self.world.folder_sharing;
        let removed = sharing
            .remove_grant(&alice(), &folder.id, &user.user_id)
            .await;
        removed.unwrap();
    }

    /// The role on a document as it is stored now.
    async fn role(&self, user: &CallerContext, document: &Document) -> Option<Role> {
        use cyberarche_application::ports::repositories::DocumentRepository;
        let stored = self.world.document_rows.get_any_tenant(&document.id);
        let stored = stored.await.unwrap().unwrap();
        let access = &self.world.sharing.access;
        access.document_role(user, &stored).await.unwrap()
    }

    async fn shared_folders(&self, user: &CallerContext) -> Vec<(String, Role)> {
        let listed = self.world.folder_sharing.list_shared_with_me(user).await;
        let listed = listed.unwrap().into_iter();
        listed.map(|(folder, role)| (folder.name, role)).collect()
    }

    async fn shared_documents(&self, user: &CallerContext) -> Vec<String> {
        let listed = self.world.sharing.list_shared_with_me(user).await.unwrap();
        listed.into_iter().map(|document| document.title).collect()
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
}

async fn folder(
    world: &World,
    workspace: &Workspace,
    name: &str,
    parent: Option<&Folder>,
) -> Folder {
    let parent = parent.map(|parent| parent.id.clone());
    let folders = &world.folders;
    let created = folders
        .create(&alice(), &workspace.id, name, None, parent)
        .await;
    created.unwrap()
}

async fn create(
    world: &World,
    caller: &CallerContext,
    folder: &Folder,
    title: &str,
) -> AppResult<Document> {
    let new = CreateDocument {
        workspace_id: folder.workspace_id.clone(),
        title: title.to_owned(),
        parent_id: None,
        teamspace_id: None,
        folder_id: Some(folder.id.clone()),
    };
    world.documents.create(caller, new).await
}

fn into(folder: &Folder) -> Target {
    Target::Folder(folder.id.clone())
}

#[tokio::test]
async fn a_grant_reaches_everything_inside_also_what_comes_later() {
    let shared = Shared::with(Role::Editor).await;
    let world = &shared.world;
    let editor = Some(Role::Editor);
    assert_eq!(shared.role(&bob(), &shared.document).await, editor);
    assert_eq!(shared.role(&carol(), &shared.document).await, None);

    let deeper = folder(world, &shared.workspace, "Deeper", Some(&shared.inner)).await;
    let later = create(world, &alice(), &deeper, "Later").await.unwrap();
    let below = world.child(&later, "Below").await;
    let moved = world.document(&shared.workspace, "Moved").await;
    assert_eq!(shared.role(&bob(), &moved).await, None);
    let placed = shared.place(&alice(), &moved, into(&deeper)).await;
    placed.unwrap();
    for document in [&later, &below, &moved] {
        assert_eq!(shared.role(&bob(), document).await, editor);
        world.edit(&bob(), document).await.unwrap();
    }
    let trashed = world.documents.trash(&alice(), &later.id).await.unwrap();
    assert_eq!(shared.role(&bob(), &trashed).await, editor);

    let listed = world
        .folders
        .list_for_workspace(&bob(), &shared.workspace.id)
        .await;
    assert_eq!(listed.unwrap().len(), 3);
    let found = world.documents.search(&bob(), "moved", 10).await.unwrap();
    assert_eq!(titles(&found), ["Moved"]);

    let out = shared.place(&alice(), &moved, Target::PrivateSpace).await;
    out.unwrap();
    assert_eq!(shared.role(&bob(), &moved).await, None);

    shared.unshare(&shared.outer, &bob()).await;
    for document in [&shared.document, &later, &below, &moved] {
        assert_eq!(shared.role(&bob(), document).await, None);
        assert!(world.edit(&bob(), document).await.is_err());
    }
    let listed = world
        .folders
        .list_for_workspace(&bob(), &shared.workspace.id)
        .await;
    assert!(listed.unwrap().is_empty());
    let found = world.documents.search(&bob(), "moved", 10).await.unwrap();
    assert!(found.is_empty());
}

#[tokio::test]
async fn a_moved_folder_takes_the_access_of_its_new_place() {
    let shared = Shared::with(Role::Editor).await;
    let other = folder(&shared.world, &shared.workspace, "Other", None).await;
    shared.share(&other, &carol(), Role::Viewer).await.unwrap();
    let folders = &shared.world.folders;
    let moved = folders
        .place(&alice(), &shared.inner.id, &into(&other))
        .await;
    moved.unwrap();
    assert_eq!(shared.role(&bob(), &shared.document).await, None);
    let role = shared.role(&carol(), &shared.document).await;
    assert_eq!(role, Some(Role::Viewer));
}

#[tokio::test]
async fn the_strongest_grant_counts_wherever_it_is() {
    let shared = Shared::with(Role::Commenter).await;
    shared
        .share(&shared.inner, &bob(), Role::Editor)
        .await
        .unwrap();
    let above = create(&shared.world, &alice(), &shared.outer, "Above").await;
    let above = above.unwrap();
    shared
        .world
        .grant(&shared.document, &bob(), Role::Viewer)
        .await;
    let role = shared.role(&bob(), &shared.document).await;
    assert_eq!(role, Some(Role::Editor));
    assert_eq!(shared.role(&bob(), &above).await, Some(Role::Commenter));
    // A grant further out raises what is inside too.
    shared
        .share(&shared.outer, &bob(), Role::Owner)
        .await
        .unwrap();
    let role = shared.role(&bob(), &shared.document).await;
    assert_eq!(role, Some(Role::Owner));
}

/// Someone who changed organization signs in with another tenant.
#[tokio::test]
async fn a_folder_grant_ends_at_the_organization() {
    let shared = Shared::with(Role::Owner).await;
    let elsewhere = bob_other_tenant();
    assert_eq!(shared.role(&elsewhere, &shared.document).await, None);
    assert!(shared.shared_folders(&elsewhere).await.is_empty());
    let folders = &shared.world.folders;
    let read = folders.get_with_role(&elsewhere, &shared.outer.id).await;
    assert_fails!(read, NotFound);
}

#[tokio::test]
async fn only_owners_share_a_folder_or_see_its_grants() {
    let shared = Shared::with(Role::Editor).await;
    let sharing = &shared.world.folder_sharing;
    let (id, bobs, carols) = (&shared.outer.id, bob().user_id, carol().user_id);
    let grant = async |by: CallerContext| {
        let user = carols.clone();
        sharing.grant(&by, id, user, Role::Viewer).await
    };
    assert_fails!(grant(bob()).await, NotAuthorized);
    assert_fails!(grant(carol()).await, NotFound);
    assert_fails!(sharing.list_grants(&bob(), id).await, NotAuthorized);
    let removed = sharing.remove_grant(&bob(), id, &bobs).await;
    assert_fails!(removed, NotAuthorized);
    let listed = shared.world.access_list.for_folder(&bob(), id).await;
    assert_fails!(listed, NotAuthorized);
    let listed = &shared.world.access_list;
    let listed = listed.for_document(&bob(), &shared.document.id).await;
    assert_fails!(listed, NotAuthorized);

    // An owner through a grant may, and may not lower themselves.
    shared
        .share(&shared.outer, &bob(), Role::Owner)
        .await
        .unwrap();
    grant(bob()).await.unwrap();
    let lowered = sharing.grant(&bob(), id, bobs.clone(), Role::Viewer).await;
    assert_fails!(lowered, ValidationFailed);
    let grants = sharing.list_grants(&alice(), id).await.unwrap();
    let grants = grants.iter();
    let grants: Vec<_> = grants
        .map(|grant| (grant.user_id.as_str(), grant.granted_by.as_str()))
        .collect();
    assert_eq!(grants, [("bob", "alice"), ("carol", "bob")]);
    // The owner of the private folder has no grant to remove.
    let removed = sharing.remove_grant(&bob(), id, &alice().user_id).await;
    assert_fails!(removed, NotFound);
}

#[tokio::test]
async fn a_folder_is_shared_only_with_active_members() {
    let shared = Shared::new().await;
    let stranger = caller("zed", "acme");
    let refused = shared.share(&shared.outer, &stranger, Role::Viewer).await;
    assert_fails!(refused, ValidationFailed);
    let grants = shared
        .world
        .folder_sharing
        .list_grants(&alice(), &shared.outer.id)
        .await;
    assert!(grants.unwrap().is_empty());
}

#[tokio::test]
async fn each_level_allows_what_it_says() {
    use Role::{Annotator, Commenter, Editor, Owner, Viewer};
    for role in [Viewer, Commenter, Annotator, Editor, Owner] {
        let shared = Shared::with(role).await;
        let (world, id) = (&shared.world, &shared.document.id);
        let sharing = &world.sharing;
        sharing.list_comments(&bob(), id).await.unwrap();
        let comment = sharing.add_comment(&bob(), id, "b1", "hi").await;
        assert_eq!(comment.is_ok(), role >= Commenter, "{role:?}");
        let edited = world.edit(&bob(), &shared.document).await;
        assert_eq!(edited.is_ok(), role >= Editor, "{role:?}");
        let created = create(world, &bob(), &shared.inner, "New").await;
        assert_eq!(created.is_ok(), role >= Editor, "{role:?}");
        let grant = sharing
            .grant_on_document(&bob(), id, carol().user_id, Viewer)
            .await;
        assert_eq!(grant.is_ok(), role == Owner, "{role:?}");
    }
}

/// Without a workspace role, in one step, for the owner of the folder.
#[tokio::test]
async fn what_an_editor_creates_belongs_to_the_owner_of_the_folder() {
    let shared = Shared::with(Role::Editor).await;
    let world = &shared.world;
    let created = create(world, &bob(), &shared.inner, "By bob").await;
    let created = created.unwrap();
    assert_eq!(created.owner_id, alice().user_id);
    assert_eq!(created.created_by, bob().user_id);
    let private = shared.place(&bob(), &created, Target::PrivateSpace).await;
    assert_fails!(private, NotAuthorized);

    let outer = &shared.outer.id;
    assert_fails!(world.folders.delete(&bob(), outer).await, NotAuthorized);
    shared.unshare(&shared.outer, &bob()).await;
    assert_eq!(shared.role(&bob(), &created).await, None);
    world.folders.delete(&alice(), outer).await.unwrap();
    assert_eq!(shared.role(&bob(), &created).await, None);
    assert_eq!(shared.role(&alice(), &created).await, Some(Role::Owner));
}

#[tokio::test]
async fn an_editor_deletes_a_folder_inside_the_shared_one() {
    let shared = Shared::with(Role::Editor).await;
    let folders = &shared.world.folders;
    folders.delete(&bob(), &shared.inner.id).await.unwrap();
    // The grant is above, so bob no longer reaches the document in the trash.
    assert_eq!(shared.role(&bob(), &shared.document).await, None);
}

#[tokio::test]
async fn only_the_topmost_shared_folder_is_listed() {
    let shared = Shared::with(Role::Viewer).await;
    let world = &shared.world;
    let viewer = Role::Viewer;
    shared
        .share(&shared.inner, &bob(), Role::Editor)
        .await
        .unwrap();
    world.grant(&shared.document, &bob(), viewer).await;
    world.clock.tick(1);
    let loose = world.document(&shared.workspace, "Loose").await;
    world.grant(&loose, &bob(), viewer).await;
    let outer = [("Outer".to_owned(), viewer)];
    assert_eq!(shared.shared_folders(&bob()).await, outer);
    assert_eq!(shared.shared_documents(&bob()).await, ["Loose"]);
    assert!(shared.shared_folders(&alice()).await.is_empty());

    shared.unshare(&shared.outer, &bob()).await;
    let inner = [("Inner".to_owned(), Role::Editor)];
    assert_eq!(shared.shared_folders(&bob()).await, inner);
    shared.unshare(&shared.inner, &bob()).await;
    assert!(shared.shared_folders(&bob()).await.is_empty());
    assert_eq!(shared.shared_documents(&bob()).await, ["Loose", "Doc"]);
}

#[tokio::test]
async fn folders_reached_through_a_teamspace_are_not_shared_with_me() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Team").await;
    let folders = &world.folders;
    let folder = folders
        .create(&alice(), &workspace.id, "Box", Some(team.id), None)
        .await
        .unwrap();
    let sharing = &world.folder_sharing;
    let bobs = bob().user_id;
    let granted = sharing
        .grant(&alice(), &folder.id, bobs, Role::Editor)
        .await;
    granted.unwrap();
    let listed = async || sharing.list_shared_with_me(&bob()).await.unwrap().len();
    assert_eq!(listed().await, 1);
    world.join(&workspace, &bob(), Role::Viewer).await;
    assert_eq!(listed().await, 0);
    let (_, role) = folders.get_with_role(&bob(), &folder.id).await.unwrap();
    assert_eq!(role, Role::Editor);
}

#[tokio::test]
async fn children_of_a_folder_are_listed_for_its_readers() {
    let shared = Shared::with(Role::Viewer).await;
    let folders = &shared.world.folders;
    let children = folders.children(&bob(), &shared.outer.id).await.unwrap();
    assert_eq!(children, [(shared.inner.clone(), Role::Viewer)]);
    // Regression: nothing told clients about a stronger share further inside.
    shared
        .share(&shared.inner, &bob(), Role::Editor)
        .await
        .unwrap();
    let children = folders.children(&bob(), &shared.outer.id).await.unwrap();
    assert_eq!(children, [(shared.inner.clone(), Role::Editor)]);
    let workspace = &shared.workspace.id;
    let listed = folders.list_for_workspace(&bob(), workspace).await.unwrap();
    let role = |id| listed.iter().find(|(folder, _)| folder.id == id).unwrap().1;
    assert_eq!(role(shared.outer.id.clone()), Role::Viewer);
    assert_eq!(role(shared.inner.id.clone()), Role::Editor);
    let hidden = folders.children(&carol(), &shared.outer.id).await;
    assert_fails!(hidden, NotFound);
}

/// The names of folders above the shared one, and of the workspace, stay hidden.
#[tokio::test]
async fn the_breadcrumb_starts_at_what_the_caller_can_read() {
    let shared = Shared::new().await;
    shared
        .share(&shared.inner, &bob(), Role::Viewer)
        .await
        .unwrap();
    let path = async |caller: CallerContext| {
        let documents = &shared.world.documents;
        let path = documents.path(&caller, &shared.document.id).await.unwrap();
        path.into_iter()
            .map(|crumb| crumb.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(path(bob()).await, ["Inner", "Doc"]);
    assert_eq!(path(alice()).await, ["WS", "Outer", "Inner", "Doc"]);
}

/// A person, their role, and the kind, name and role of each source.
type Listed = (String, Role, Vec<(&'static str, Option<String>, Role)>);

fn listed(people: Vec<PersonAccess>) -> Vec<Listed> {
    let describe = |person: PersonAccess| {
        let sources = person.sources.into_iter();
        let sources = sources.map(|source| (source.kind, source.name, source.role));
        (person.user_id.0, person.role, sources.collect())
    };
    people.into_iter().map(describe).collect()
}

#[tokio::test]
async fn owners_see_every_source_of_access() {
    let shared = Shared::with(Role::Editor).await;
    let (world, document) = (&shared.world, &shared.document);
    let name = |name: &str| Some(name.to_owned());
    world.grant(document, &bob(), Role::Viewer).await;
    let sharing = &world.sharing;
    let link = sharing
        .create_share_link(&alice(), &document.id, SharePermission::View, None)
        .await;
    let link = link.unwrap();
    sharing.open_share_link(&carol(), &link.id).await.unwrap();

    let access = &world.access_list;
    let people = access.for_document(&alice(), &document.id).await.unwrap();
    let alices = (
        "alice".to_owned(),
        Role::Owner,
        vec![("private_owner", name("Doc"), Role::Owner)],
    );
    let bobs = vec![
        ("folder", name("Outer"), Role::Editor),
        ("document", name("Doc"), Role::Viewer),
    ];
    let expected = [
        alices,
        ("bob".to_owned(), Role::Editor, bobs),
        (
            "carol".to_owned(),
            Role::Viewer,
            vec![("link", None, Role::Viewer)],
        ),
    ];
    assert_eq!(listed(people), expected);
    sharing
        .revoke_share_link(&alice(), &document.id, &link.id)
        .await
        .unwrap();
    let people = access.for_document(&alice(), &document.id).await.unwrap();
    assert_eq!(people.len(), 2);

    // An owner of the inner folder alone learns no name from above.
    shared
        .share(&shared.inner, &carol(), Role::Owner)
        .await
        .unwrap();
    let people = access.for_folder(&carol(), &shared.inner.id).await.unwrap();
    let bobs = vec![("folder", None, Role::Editor)];
    assert!(listed(people).contains(&("bob".to_owned(), Role::Editor, bobs)));
}

#[tokio::test]
async fn members_of_the_teamspace_are_sources_of_access() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Doc").await;
    world.join(&workspace, &bob(), Role::Commenter).await;
    let access = &world.access_list;
    let people = access.for_document(&alice(), &document.id).await.unwrap();
    let name = |name: &str| Some(name.to_owned());
    let expected = [
        (
            "alice".to_owned(),
            Role::Owner,
            vec![
                ("workspace", name("Docs"), Role::Owner),
                ("teamspace", name("Team"), Role::Owner),
            ],
        ),
        (
            "bob".to_owned(),
            Role::Commenter,
            vec![("workspace", name("Docs"), Role::Commenter)],
        ),
    ];
    assert_eq!(listed(people), expected);

    // An owner by a document grant only may not read either name.
    world.grant(&document, &carol(), Role::Owner).await;
    let people = access.for_document(&carol(), &document.id).await.unwrap();
    let names = listed(people)
        .into_iter()
        .flat_map(|(_, _, sources)| sources);
    let names: Vec<_> = names.filter_map(|(_, name, _)| name).collect();
    assert_eq!(names, ["Doc"]);
}

/// An outsider with an owner grant from earlier keeps it, and learns nothing new.
#[tokio::test]
async fn an_owner_from_outside_does_not_see_who_has_access() {
    let shared = Shared::new().await;
    let document = &shared.document;
    shared.world.grant(document, &bob(), Role::Owner).await;
    let elsewhere = bob_other_tenant();
    let role = shared.role(&elsewhere, document).await;
    assert_eq!(role, Some(Role::Owner));
    let access = &shared.world.access_list;
    let listed = access.for_document(&elsewhere, &document.id).await;
    assert_fails!(listed, NotFound);
}

/// Regression: only workspace members were notified.
#[tokio::test]
async fn a_person_with_only_a_folder_share_is_notified_of_a_mention() {
    let shared = Shared::with(Role::Viewer).await;
    let sharing = &shared.world.sharing;
    let id = &shared.document.id;
    let body = "@[bob] and @[carol], and @[nobody]";
    sharing.add_comment(&alice(), id, "b1", body).await.unwrap();
    let unread = async |user: CallerContext| {
        let notifications = &shared.world.notifications;
        notifications.unread_count(&user).await.unwrap()
    };
    assert_eq!(unread(bob()).await, 1);
    assert_eq!(unread(carol()).await, 0);
}

#[tokio::test]
async fn files_are_read_and_stored_through_the_document() {
    let shared = Shared::with(Role::Viewer).await;
    let (world, id) = (&shared.world, &shared.document.id);
    let files = &world.files;
    let upload = files.upload_to_document(&bob(), id, PNG.to_vec()).await;
    assert_fails!(upload, NotAuthorized);
    shared
        .share(&shared.outer, &bob(), Role::Editor)
        .await
        .unwrap();
    let upload = files.upload_to_document(&bob(), id, PNG.to_vec()).await;
    let upload = upload.unwrap();
    let workspace = &shared.workspace.id;
    let url = format!("/api/v1/workspaces/{workspace}/files/{}", upload.id);
    assert_eq!(upload.url, url);
    let read = async |user: CallerContext, file: &str| -> Result<bool, AppError> {
        let file = files.get_file_of_document(&user, id, file).await?;
        Ok(file.is_some())
    };

    // Not before the document refers to it, which is noticed at once.
    assert!(!read(bob(), &upload.id).await.unwrap());
    let image = paragraph("other", &format!("{url}0"));
    world.add_blocks(&shared.document, &[image]).await;
    assert!(!read(bob(), &upload.id).await.unwrap());
    let image = serde_json::json!({"id": "i", "type": "image", "data": {"url": url}});
    world.add_blocks(&shared.document, &[image]).await;
    assert!(read(bob(), &upload.id).await.unwrap());
    assert_fails!(read(carol(), &upload.id).await, NotAuthorized);

    // Access is checked each time, also for a file served a moment ago.
    shared.unshare(&shared.outer, &bob()).await;
    assert_fails!(read(bob(), &upload.id).await, NotAuthorized);
}

/// The address is remembered for a short time only.
#[tokio::test]
async fn a_file_that_the_document_drops_is_soon_no_longer_served() {
    let shared = Shared::new().await;
    let (world, id) = (&shared.world, &shared.document.id);
    let files = &world.files;
    let upload = files.upload_to_document(&alice(), id, PNG.to_vec()).await;
    let upload = upload.unwrap();
    let block = |url: &str| serde_json::json!({"id": "i", "type": "image", "data": {"url": url}});
    let image = block(&upload.url);
    world.add_blocks(&shared.document, &[image]).await;
    let served = async || {
        let file = files.get_file_of_document(&alice(), id, &upload.id).await;
        file.unwrap().is_some()
    };
    assert!(served().await);
    let agent = &world.agent;
    let replaced = agent.replace_block(&alice(), id, "i", &block("")).await;
    replaced.unwrap();
    world.clock.tick(29);
    assert!(served().await);
    world.clock.tick(1);
    assert!(!served().await);
}
