use crate::world::*;
use cyberarche_application::memory::MemoryDirectory;
use cyberarche_application::ports::identity::{DirectoryPage, DirectoryUser};
use cyberarche_application::use_cases::org_directory::OrgDirectoryUseCases;
use cyberarche_domain::memberships::Role;
use std::collections::HashMap;
use std::sync::Arc;

fn acme() -> OrgDirectoryUseCases {
    let user = |id: &str| DirectoryUser {
        id: id.to_owned(),
        email: Some(format!("{id}@acme.test")),
        avatar_url: None,
        is_active: id != "ada",
    };
    let users = HashMap::from([(
        "acme".to_owned(),
        ["alice", "bob", "ada"].map(user).to_vec(),
    )]);
    OrgDirectoryUseCases {
        directory: Some(Arc::new(MemoryDirectory(users))),
    }
}

fn user_ids(page: &DirectoryPage) -> Vec<&str> {
    page.users.iter().map(|user| user.id.as_str()).collect()
}

#[tokio::test]
async fn lists_the_callers_org() {
    let page = acme().list_org_users(&alice(), None, 1, 50).await.unwrap();
    assert_eq!(user_ids(&page), ["alice", "bob", "ada"]);
    assert_eq!(page.total, 3);
}

#[tokio::test]
async fn search_filters_by_email() {
    let page = acme()
        .list_org_users(&alice(), Some("ADA"), 1, 50)
        .await
        .unwrap();
    assert_eq!(user_ids(&page), ["ada"]);
    assert_eq!(page.total, 1);
}

#[tokio::test]
async fn pagination() {
    let page = acme().list_org_users(&alice(), None, 2, 2).await.unwrap();
    assert_eq!(user_ids(&page), ["ada"]);
    assert_eq!((page.total, page.page, page.page_size), (3, 2, 2));
}

#[tokio::test]
async fn personal_tenant_gets_an_empty_page_not_an_error() {
    let cases = OrgDirectoryUseCases { directory: None };
    let page = cases
        .list_org_users(&caller("solo", "solo"), None, 1, 50)
        .await
        .unwrap();
    assert!(page.users.is_empty());
    assert_eq!(page.total, 0);
}

#[tokio::test]
async fn unconfigured_directory_is_unavailable() {
    let cases = OrgDirectoryUseCases { directory: None };
    assert_fails!(
        cases.list_org_users(&alice(), None, 1, 50).await,
        UpstreamUnavailable
    );
}

#[tokio::test]
async fn nobody_is_a_colleague_without_a_directory() {
    let cases = OrgDirectoryUseCases { directory: None };
    let (alice, bob) = (alice(), bob().user_id);
    let check = async |current, role| cases.require_colleague(&alice, &bob, current, role).await;
    assert_fails!(check(None, Role::Viewer).await, UpstreamUnavailable);
    let raised = check(Some(Role::Viewer), Role::Editor).await;
    assert_fails!(raised, UpstreamUnavailable);
    check(Some(Role::Editor), Role::Editor).await.unwrap();
}
