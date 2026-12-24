use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::documents::CreateDocument;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::sharing::SharePermission;
use cyberarche_domain::teamspaces::Teamspace;
use cyberarche_domain::workspaces::Workspace;

async fn team(world: &World) -> (Workspace, Teamspace) {
    let workspace = world.workspace("WS").await;
    let teamspace = world.teamspace(&workspace, "Team").await;
    (workspace, teamspace)
}

async fn team_folder(world: &World, team: &Teamspace, name: &str) -> Folder {
    let id = Some(team.id.clone());
    world
        .folders
        .create(&alice(), &team.workspace_id, name, id, None)
        .await
        .unwrap()
}

async fn sub_folder(world: &World, parent: &Folder, name: &str) -> Folder {
    let id = Some(parent.id.clone());
    world
        .folders
        .create(&alice(), &parent.workspace_id, name, None, id)
        .await
        .unwrap()
}

async fn private_folder(world: &World, workspace: &Workspace, name: &str) -> Folder {
    world
        .folders
        .create(&alice(), &workspace.id, name, None, None)
        .await
        .unwrap()
}

async fn names(world: &World, caller: &CallerContext, workspace: &Workspace) -> Vec<String> {
    let folders = world
        .folders
        .list_for_workspace(caller, &workspace.id)
        .await
        .unwrap();
    folders.into_iter().map(|(folder, _)| folder.name).collect()
}

#[tokio::test]
async fn create_folder_in_a_teamspace_visible_to_members() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    team_folder(&world, &team, "Research").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_eq!(names(&world, &bob(), &workspace).await, ["Research"]);
}

#[tokio::test]
async fn private_folder_is_creator_only() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    private_folder(&world, &workspace, "My stuff").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_eq!(names(&world, &alice(), &workspace).await, ["My stuff"]);
    assert!(names(&world, &bob(), &workspace).await.is_empty());
}

#[tokio::test]
async fn folders_nest_and_inherit_scope() {
    let world = World::default();
    let (_, team) = team(&world).await;
    let parent = team_folder(&world, &team, "Parent").await;
    let child = sub_folder(&world, &parent, "Child").await;
    assert_eq!(child.parent_folder_id, Some(parent.id.clone()));
    assert_eq!(child.teamspace_id, Some(team.id));
    let children = world.folders.children(&alice(), &parent.id).await.unwrap();
    assert_eq!(children, [(child, Role::Owner)]);
}

#[tokio::test]
async fn deleting_a_folder_trashes_its_documents() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let folder = team_folder(&world, &team, "Box").await;
    let document = world.team_document(&team, "Doc").await;
    let placed = world
        .documents
        .place_in_folder(&alice(), &document.id, &folder.id)
        .await
        .unwrap();
    assert_eq!(placed.folder_id.as_ref(), Some(&folder.id));
    assert_eq!(placed.teamspace_id.as_ref(), Some(&team.id));

    world.folders.delete(&alice(), &folder.id).await.unwrap();

    let trashed = world
        .documents
        .list_trashed(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(ids(&trashed), [&document.id]);
    let restored = world
        .documents
        .restore(&alice(), &document.id)
        .await
        .unwrap();
    assert!(!restored.trashed);
    assert_eq!(restored.folder_id, None);
    assert_eq!(restored.teamspace_id, Some(team.id));
}

#[tokio::test]
async fn deleting_a_folder_trashes_documents_in_sub_folders() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let parent = team_folder(&world, &team, "Parent").await;
    let child = sub_folder(&world, &parent, "Child").await;
    let document = world.team_document(&team, "Deep").await;
    world
        .documents
        .place_in_folder(&alice(), &document.id, &child.id)
        .await
        .unwrap();
    world.folders.delete(&alice(), &parent.id).await.unwrap();
    let trashed = world
        .documents
        .list_trashed(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(ids(&trashed), [&document.id]);
}

#[tokio::test]
async fn deleting_a_teamspace_trashes_its_documents_and_folders() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let folder = team_folder(&world, &team, "Box").await;
    let loose = world.team_document(&team, "Loose").await;
    let foldered = world.team_document(&team, "Foldered").await;
    world
        .documents
        .place_in_folder(&alice(), &foldered.id, &folder.id)
        .await
        .unwrap();

    world.teamspaces.delete(&alice(), &team.id).await.unwrap();

    assert!(
        world
            .teamspaces
            .list(&alice(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(names(&world, &alice(), &workspace).await.is_empty());
    let trashed = world
        .documents
        .list_trashed(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(ids(&trashed), [&loose.id, &foldered.id]);
    let restored = world.documents.restore(&alice(), &loose.id).await.unwrap();
    assert_eq!((restored.teamspace_id, restored.folder_id), (None, None));
}

#[tokio::test]
async fn non_owner_cannot_delete_a_teamspace() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_fails!(
        world.teamspaces.delete(&bob(), &team.id).await,
        NotAuthorized
    );
    assert_eq!(
        world
            .teamspaces
            .list(&alice(), &workspace.id)
            .await
            .unwrap(),
        [team]
    );
}

#[tokio::test]
async fn place_in_private_folder_makes_document_private() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let shared = world.team_document(&team, "Doc").await;
    let mine = private_folder(&world, &workspace, "Mine").await;
    let moved = world
        .documents
        .place_in_folder(&alice(), &shared.id, &mine.id)
        .await
        .unwrap();
    assert_eq!(moved.teamspace_id, None);
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_fails!(world.documents.get(&bob(), &shared.id).await, NotAuthorized);
}

#[tokio::test]
async fn list_private_returns_only_callers_own_loose_docs() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let mine = world.document(&workspace, "Mine").await;
    world.team_document(&team, "Shared").await;
    let private = world
        .documents
        .list_private(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(ids(&private), [&mine.id]);
    world.join(&workspace, &bob(), Role::Editor).await;
    assert!(
        world
            .documents
            .list_private(&bob(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn non_editor_cannot_create_teamspace_folder() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    world.join(&workspace, &bob(), Role::Viewer).await;
    let result = world
        .folders
        .create(&bob(), &workspace.id, "Nope", Some(team.id), None)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn move_document_to_a_teamspace() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let private = world.document(&workspace, "Loose").await;
    let moved = world
        .documents
        .move_to_teamspace(&alice(), &private.id, &team.id)
        .await
        .unwrap();
    assert_eq!((moved.teamspace_id, moved.folder_id), (Some(team.id), None));
    world.join(&workspace, &bob(), Role::Editor).await;
    assert_eq!(
        world.documents.get(&bob(), &private.id).await.unwrap().id,
        private.id
    );
}

#[tokio::test]
async fn move_out_of_folder_to_private() {
    let world = World::default();
    let (_, team) = team(&world).await;
    let folder = team_folder(&world, &team, "Box").await;
    let document = world.team_document(&team, "Doc").await;
    world
        .documents
        .place_in_folder(&alice(), &document.id, &folder.id)
        .await
        .unwrap();
    let moved = world
        .documents
        .move_to_private(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!((moved.teamspace_id, moved.folder_id), (None, None));
}

/// Regression: an editor through a link could file the document in a container of
/// their own, and kept access after the link was revoked.
#[tokio::test]
async fn an_editor_through_a_link_or_grant_cannot_relocate_a_document() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let folder = team_folder(&world, &team, "Box").await;
    let linked = world.document(&workspace, "Linked").await;
    let granted = world.document(&workspace, "Granted").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let link = world
        .sharing
        .create_share_link(&alice(), &linked.id, SharePermission::Edit, None)
        .await
        .unwrap();
    world
        .sharing
        .open_share_link(&bob(), &link.id)
        .await
        .unwrap();
    world.grant(&granted, &bob(), Role::Editor).await;

    let documents = &world.documents;
    for document in [&linked, &granted] {
        world.edit(&bob(), document).await.unwrap();
        let id = &document.id;
        let placed = documents.place_in_folder(&bob(), id, &folder.id).await;
        assert_fails!(placed, NotAuthorized);
        let moved = documents.move_to_teamspace(&bob(), id, &team.id).await;
        assert_fails!(moved, NotAuthorized);
        let private = documents.move_to_private(&bob(), id).await;
        assert_fails!(private, NotAuthorized);
    }
}

#[tokio::test]
async fn an_editor_of_the_teamspace_relocates_its_documents() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let folder = team_folder(&world, &team, "Box").await;
    let document = world.team_document(&team, "Doc").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let placed = world
        .documents
        .place_in_folder(&bob(), &document.id, &folder.id)
        .await;
    assert_eq!(placed.unwrap().folder_id, Some(folder.id));
}

/// Regression: any folder of the organization was accepted.
#[tokio::test]
async fn a_document_is_placed_only_in_an_editable_folder_of_its_workspace() {
    let world = World::default();
    let (workspace, team) = team(&world).await;
    let document = world.document(&workspace, "Doc").await;
    let elsewhere = world.workspace("Elsewhere").await;
    let foreign = private_folder(&world, &elsewhere, "Foreign").await;
    let place = async |caller: &CallerContext, document, folder| {
        let documents = &world.documents;
        documents.place_in_folder(caller, document, folder).await
    };
    let result = place(&alice(), &document.id, &foreign.id).await;
    assert_fails!(result, ValidationFailed);

    let own = CreateDocument {
        workspace_id: workspace.id.clone(),
        title: "Own".to_owned(),
        parent_id: None,
        teamspace_id: None,
        folder_id: None,
    };
    world.join(&workspace, &carol(), Role::Editor).await;
    let own = world.documents.create(&carol(), own).await.unwrap();
    let hidden = private_folder(&world, &workspace, "Hidden").await;
    assert_fails!(place(&carol(), &own.id, &hidden.id).await, NotFound);

    let read_only = team_folder(&world, &team, "Read only").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let result = place(&carol(), &own.id, &read_only.id).await;
    assert_fails!(result, NotAuthorized);
}
