use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::teamspaces::Teamspace;

async fn add_member(world: &World, team: &Teamspace, user: &CallerContext, role: Role) {
    let user = user.user_id.clone();
    world
        .teamspaces
        .add_member(&alice(), &team.id, user, role)
        .await
        .unwrap();
}

#[tokio::test]
async fn create_makes_the_creator_an_owner() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Tessera").await;
    assert_eq!(team.workspace_id, workspace.id);
    let members = world.teamspaces.members(&alice(), &team.id).await.unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(
        (&members[0].user_id, members[0].role),
        (&alice().user_id, Role::Owner)
    );
}

#[tokio::test]
async fn documents_live_under_their_teamspace() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Tessera").await;
    let inside = world.team_document(&team, "Team doc").await;
    world.document(&workspace, "Loose doc").await;
    let listed = world
        .teamspaces
        .documents(&alice(), &team.id)
        .await
        .unwrap();
    assert_eq!(ids(&listed), [&inside.id]);
    assert_eq!(inside.teamspace_id, Some(team.id));
}

#[tokio::test]
async fn cross_workspace_teamspace_is_rejected() {
    let world = World::default();
    let a = world.workspace("A").await;
    let b = world.workspace("B").await;
    let team = world.teamspace(&b, "B team").await;
    assert_fails!(
        world.document_in(&a.id, "x", None, Some(team.id)).await,
        ValidationFailed
    );
}

#[tokio::test]
async fn teamspace_membership_grants_document_access() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Tessera").await;
    let document = world.team_document(&team, "Team doc").await;
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
    add_member(&world, &team, &bob(), Role::Editor).await;
    assert_eq!(
        world.documents.get(&bob(), &document.id).await.unwrap().id,
        document.id
    );
    world.edit(&bob(), &document).await.unwrap();
}

#[tokio::test]
async fn effective_role_is_the_strongest_of_workspace_and_teamspace() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "T").await;
    let document = world.team_document(&team, "Doc").await;
    world.join(&workspace, &bob(), Role::Viewer).await;
    add_member(&world, &team, &bob(), Role::Editor).await;
    world.edit(&bob(), &document).await.unwrap();
}

#[tokio::test]
async fn document_grant_still_overrides_a_stronger_teamspace_role() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "T").await;
    let document = world.team_document(&team, "Doc").await;
    add_member(&world, &team, &bob(), Role::Editor).await;
    world.grant(&document, &bob(), Role::Viewer).await;
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
}

#[tokio::test]
async fn only_teamspace_owners_manage_membership() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "T").await;
    add_member(&world, &team, &bob(), Role::Editor).await;
    let carol = carol().user_id;
    let result = world
        .teamspaces
        .add_member(&bob(), &team.id, carol, Role::Viewer)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn non_member_without_workspace_role_sees_no_teamspaces() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "T").await;
    assert!(
        world
            .teamspaces
            .list(&bob(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_fails!(
        world.teamspaces.documents(&bob(), &team.id).await,
        NotAuthorized
    );
    add_member(&world, &team, &bob(), Role::Viewer).await;
    assert_eq!(
        world.teamspaces.list(&bob(), &workspace.id).await.unwrap(),
        [team]
    );
}

#[tokio::test]
async fn removing_a_member_revokes_access() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "T").await;
    let document = world.team_document(&team, "Doc").await;
    add_member(&world, &team, &bob(), Role::Editor).await;
    world.documents.get(&bob(), &document.id).await.unwrap();
    world
        .teamspaces
        .remove_member(&alice(), &team.id, &bob().user_id)
        .await
        .unwrap();
    assert_fails!(
        world.documents.get(&bob(), &document.id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn favorites_are_per_user_and_require_view_access() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Fav").await;
    world.favorites.add(&alice(), &document.id).await.unwrap();
    assert_eq!(
        ids(&world.favorites.list(&alice()).await.unwrap()),
        [&document.id]
    );
    assert!(world.favorites.list(&bob()).await.unwrap().is_empty());
    assert_fails!(
        world.favorites.add(&bob(), &document.id).await,
        NotAuthorized
    );
    world
        .favorites
        .remove(&alice(), &document.id)
        .await
        .unwrap();
    assert!(world.favorites.list(&alice()).await.unwrap().is_empty());
}

#[tokio::test]
async fn trashed_favorites_drop_out_of_the_list() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Fav").await;
    world.favorites.add(&alice(), &document.id).await.unwrap();
    world.documents.trash(&alice(), &document.id).await.unwrap();
    assert!(world.favorites.list(&alice()).await.unwrap().is_empty());
}
