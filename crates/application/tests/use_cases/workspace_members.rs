use crate::world::*;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::identity::{Directory, DirectoryPage, DirectoryUser};
use cyberarche_application::ports::repositories::MembershipRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_domain::DomainError;
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use cyberarche_domain::workspaces::Workspace;
use std::sync::Arc;

async fn workspace_with_bob(world: &World, role: Role) -> Workspace {
    let workspace = world.workspace("WS").await;
    world.invite(&workspace, &bob(), role).await;
    workspace
}

#[tokio::test]
async fn any_member_lists_members() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let listed = world
        .members
        .list_members(&bob(), &workspace.id)
        .await
        .unwrap();
    let roles: Vec<_> = listed
        .iter()
        .map(|m| (m.membership.user_id.as_str(), m.membership.role))
        .collect();
    assert_eq!(roles, [("alice", Role::Owner), ("bob", Role::Editor)]);
}

#[tokio::test]
async fn non_members_cannot_list() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    assert_fails!(
        world.members.list_members(&carol(), &workspace.id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn listing_enriches_from_the_directory() {
    let world = World::with_users(vec![
        DirectoryUser {
            id: "alice".to_owned(),
            email: Some("alice@acme.test".to_owned()),
            avatar_url: Some("http://a/1".to_owned()),
            is_active: true,
        },
        person("bob"),
    ]);
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let listed = world
        .members
        .list_members(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(listed[0].membership.user_id.as_str(), "alice");
    assert_eq!(listed[0].email.as_deref(), Some("alice@acme.test"));
    assert_eq!(listed[0].avatar_url.as_deref(), Some("http://a/1"));
    assert_eq!(listed[1].membership.user_id.as_str(), "bob");
    assert_eq!(listed[1].email, None);
}

#[tokio::test]
async fn callers_own_row_falls_back_to_claims_email() {
    let world = World::default();
    let me = CallerContext {
        email: Some("alice@acme.test".to_owned()),
        ..alice()
    };
    let workspace = world.workspaces.create(&me, "WS").await.unwrap();
    let listed = world
        .members
        .list_members(&me, &workspace.id)
        .await
        .unwrap();
    assert_eq!(listed[0].email.as_deref(), Some("alice@acme.test"));
}

struct FailingDirectory;

#[async_trait]
impl Directory for FailingDirectory {
    async fn list_org_users(
        &self,
        _org_id: &str,
        _search: Option<&str>,
        _page: usize,
        _page_size: usize,
    ) -> AppResult<DirectoryPage> {
        Err(DomainError::UpstreamUnavailable("down".to_owned()).into())
    }

    async fn find_member(&self, _: &str, _: &str) -> AppResult<Option<DirectoryUser>> {
        Err(DomainError::UpstreamUnavailable("down".to_owned()).into())
    }
}

#[tokio::test]
async fn listing_survives_a_directory_outage() {
    let world = World::with_directory(Arc::new(FailingDirectory));
    let workspace = world.workspace("WS").await;
    let bob = WorkspaceMembership {
        workspace_id: workspace.id.clone(),
        user_id: bob().user_id,
        role: Role::Editor,
        granted_at: world.clock.now(),
    };
    world.memberships.add_workspace_member(&bob).await.unwrap();
    let listed = world
        .members
        .list_members(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|member| member.email.is_none()));
}

#[tokio::test]
async fn owner_changes_a_members_role() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let bob = bob().user_id;
    let updated = world
        .members
        .set_member_role(&alice(), &workspace.id, &bob, Role::Commenter)
        .await;
    assert_eq!(updated.unwrap().role, Role::Commenter);
    let stored = world
        .memberships
        .workspace_role(&workspace.id, &bob)
        .await
        .unwrap();
    assert_eq!(stored.unwrap().role, Role::Commenter);
}

#[tokio::test]
async fn non_owner_cannot_change_roles() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let alice = alice().user_id;
    let result = world
        .members
        .set_member_role(&bob(), &workspace.id, &alice, Role::Viewer)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn changing_an_unknown_member_is_not_found() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let carol = carol().user_id;
    let result = world
        .members
        .set_member_role(&alice(), &workspace.id, &carol, Role::Viewer)
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn owner_removes_a_member() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let bob = bob().user_id;
    world
        .members
        .remove_member(&alice(), &workspace.id, &bob)
        .await
        .unwrap();
    assert_eq!(
        world
            .memberships
            .workspace_role(&workspace.id, &bob)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn non_owner_cannot_remove() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let result = world
        .members
        .remove_member(&bob(), &workspace.id, &alice().user_id)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn the_last_owner_cannot_be_demoted() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let own = alice().user_id;
    let result = world
        .members
        .set_member_role(&alice(), &workspace.id, &own, Role::Editor)
        .await;
    assert_fails!(result, Conflict);
}

#[tokio::test]
async fn the_last_owner_cannot_be_removed() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let result = world
        .members
        .remove_member(&alice(), &workspace.id, &alice().user_id)
        .await;
    assert_fails!(result, Conflict);
}

#[tokio::test]
async fn one_of_several_owners_can_be_demoted() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Owner).await;
    let own = alice().user_id;
    let updated = world
        .members
        .set_member_role(&alice(), &workspace.id, &own, Role::Editor)
        .await;
    assert_eq!(updated.unwrap().role, Role::Editor);
}

#[tokio::test]
async fn the_invite_upsert_cannot_demote_the_last_owner() {
    let world = World::default();
    let workspace = workspace_with_bob(&world, Role::Editor).await;
    let own = alice().user_id;
    let result = world
        .sharing
        .invite_to_workspace(&alice(), &workspace.id, own, Role::Viewer)
        .await;
    assert_fails!(result, Conflict);
}
