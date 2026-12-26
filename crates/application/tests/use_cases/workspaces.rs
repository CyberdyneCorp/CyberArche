use crate::world::*;
use cyberarche_application::authz::AccessControl;
use cyberarche_application::memory::*;
use cyberarche_application::ports::rag::Rag;
use cyberarche_application::ports::repositories::MembershipRepository;
use cyberarche_application::use_cases::workspaces::WorkspaceUseCases;
use cyberarche_domain::memberships::Role;
use std::sync::Arc;

#[tokio::test]
async fn create_workspace_grants_owner_to_creator() {
    let world = World::default();
    let workspace = world.workspace("Engineering").await;
    assert_eq!(workspace.tenant_id, alice().tenant_id);
    let member = world
        .memberships
        .workspace_role(&workspace.id, &alice().user_id)
        .await
        .unwrap();
    assert_eq!(member.unwrap().role, Role::Owner);
}

#[tokio::test]
async fn workspaces_are_tenant_isolated() {
    let world = World::default();
    world.workspace("Acme Docs").await;
    assert!(
        world
            .workspaces
            .list(&bob_other_tenant())
            .await
            .unwrap()
            .is_empty()
    );
    let mine = world.workspaces.list(&alice()).await.unwrap();
    assert_eq!(
        mine.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(),
        ["Acme Docs"]
    );
}

#[tokio::test]
async fn get_returns_the_workspace() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    assert_eq!(
        world.workspaces.get(&alice(), &workspace.id).await.unwrap(),
        workspace
    );
}

#[tokio::test]
async fn get_missing_workspace_raises_not_found() {
    let world = World::default();
    assert_fails!(
        world.workspaces.get(&alice(), &"nope".into()).await,
        NotFound
    );
}

#[tokio::test]
async fn get_is_tenant_isolated() {
    let world = World::default();
    let workspace = world.workspace("Acme Docs").await;
    assert_fails!(
        world
            .workspaces
            .get(&bob_other_tenant(), &workspace.id)
            .await,
        NotFound
    );
}

fn with_rag(rag: Option<Arc<MemoryRag>>, memberships: Arc<MemoryMemberships>) -> WorkspaceUseCases {
    let access = AccessControl::new(
        memberships.clone(),
        Arc::new(MemoryTeamspaces::default()),
        Arc::new(MemoryShareLinks::default()),
        Arc::new(MemoryFolders::default()),
        Arc::new(FixedClock::default()),
    );
    WorkspaceUseCases {
        workspaces: Arc::new(MemoryWorkspaces::default()),
        memberships,
        access,
        clock: Arc::new(FixedClock::default()),
        ids: Arc::new(SequentialIds::default()),
        rag: rag.map(|rag| rag as Arc<dyn Rag>),
    }
}

#[tokio::test]
async fn create_provisions_an_isolated_rag_project() {
    let rag = Arc::new(MemoryRag::default());
    let workspaces = with_rag(Some(rag.clone()), Arc::default());
    let workspace = workspaces.create(&alice(), "With RAG").await.unwrap();
    let slug = workspace.rag_project_slug.unwrap();
    assert_eq!(rag.files(&slug), Some(Vec::new()));
}

#[tokio::test]
async fn create_without_rag_leaves_slug_unset() {
    let workspaces = with_rag(None, Arc::default());
    let workspace = workspaces.create(&alice(), "No RAG").await.unwrap();
    assert_eq!(workspace.rag_project_slug, None);
    let stored = workspaces.get(&alice(), &workspace.id).await.unwrap();
    assert_eq!(stored.rag_project_slug, None);
}

#[tokio::test]
async fn rag_provider_outage_defers_provisioning() {
    let memberships = Arc::new(MemoryMemberships::default());
    let rag = Arc::new(MemoryRag::default());
    rag.set_down(true);
    let workspaces = with_rag(Some(rag), memberships.clone());
    let workspace = workspaces.create(&alice(), "Deferred").await.unwrap();
    assert_eq!(workspace.rag_project_slug, None);
    let member = memberships
        .workspace_role(&workspace.id, &alice().user_id)
        .await
        .unwrap();
    assert_eq!(member.unwrap().role, Role::Owner);
}
