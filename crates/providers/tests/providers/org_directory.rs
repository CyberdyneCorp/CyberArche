use crate::support::{DOWN, Server, http, json};
use cyberarche_application::AppResult;
use cyberarche_application::memory::FixedClock;
use cyberarche_application::ports::identity::{Directory, DirectoryPage, DirectoryUser};
use cyberarche_domain::DomainError;
use cyberarche_providers::{AuthConfig, CyberdyneDirectory, StaticToken};
use serde_json::json;
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn directory(base_url: &str, clock: Arc<FixedClock>) -> CyberdyneDirectory {
    let config = AuthConfig {
        base_url: base_url.to_owned(),
        ..AuthConfig::default()
    };
    let token = Arc::new(StaticToken("service-token".into()));
    CyberdyneDirectory::new(&config, http(), token, clock).unwrap()
}

async fn list(base_url: &str, org: &str, search: Option<&str>) -> AppResult<DirectoryPage> {
    let directory = directory(base_url, Arc::default());
    directory.list_org_users(org, search, 1, 50).await
}

/// A directory with this many active members, `u0` and so on, `failing_page` of
/// which cannot be read.
async fn organization(size: usize, failing_page: usize) -> Server {
    Server::start(move |request| {
        let number = |name| request.query[name].parse::<usize>().unwrap();
        let (page, page_size) = (number("page"), number("page_size"));
        if page == failing_page {
            return json(500, json!({}));
        }
        let ids = (0..size).skip((page - 1) * page_size).take(page_size);
        let members: Vec<_> = ids.map(|n| json!({"id": format!("u{n}")})).collect();
        json(200, json!({"members": members, "total": size}))
    })
    .await
}

fn assert_unavailable<T: Debug>(result: AppResult<T>) {
    let error = result.unwrap_err();
    let is_outage = matches!(error.domain(), Some(DomainError::UpstreamUnavailable(_)));
    assert!(is_outage, "{error:?}");
}

#[tokio::test]
async fn adapter_calls_the_org_members_endpoint_with_the_service_token() {
    let members = json!([
        {"id": "u1", "email": "u1@acme.test", "avatar_url": null, "is_active": true},
        {"id": null, "email": "no-id@acme.test"},
    ]);
    let body = json!({"members": members, "total": 7, "page": 1, "page_size": 50});
    let server = Server::json(200, body).await;
    let page = list(&server.url, "org-1", Some("u1")).await.unwrap();
    let user = DirectoryUser {
        id: "u1".into(),
        email: Some("u1@acme.test".into()),
        avatar_url: None,
        is_active: true,
    };
    let users = vec![user];
    assert_eq!(
        page,
        DirectoryPage {
            users,
            total: 7,
            page: 1,
            page_size: 50
        }
    );
    let request = server.request();
    assert_eq!(request.path, "/api/v1/orgs/org-1/members");
    assert_eq!(request.header("authorization"), "Bearer service-token");
    let query = [("page", "1"), ("page_size", "50"), ("search", "u1")];
    assert_eq!(
        request.query,
        query.map(|(k, v)| (k.into(), v.into())).into()
    );
}

#[tokio::test]
async fn adapter_treats_an_unknown_org_as_unavailable() {
    let server = Server::json(404, json!({"detail": "org not found"})).await;
    assert_unavailable(list(&server.url, "gone", None).await);
    let directory = directory(&server.url, Arc::default());
    assert_unavailable(directory.find_member("gone", "u1").await);
}

#[tokio::test]
async fn an_answer_without_members_is_no_answer() {
    let server = Server::json(200, json!({})).await;
    let directory = directory(&server.url, Arc::default());
    assert_unavailable(directory.find_member("org-1", "u1").await);
}

#[tokio::test]
async fn a_refused_token_is_no_answer() {
    let server = Server::json(401, json!({})).await;
    let directory = directory(&server.url, Arc::default());
    assert_unavailable(directory.find_member("org-1", "u1").await);
}

#[tokio::test]
async fn a_member_is_found_on_any_page() {
    let server = organization(450, 0).await;
    let directory = directory(&server.url, Arc::default());
    let found = directory.find_member("org-1", "u449").await.unwrap();
    assert_eq!(found.unwrap().id, "u449");
    assert_eq!(server.requests().len(), 3);
    assert_eq!(directory.find_member("org-1", "x").await.unwrap(), None);
}

#[tokio::test]
async fn a_page_that_cannot_be_read_is_no_answer() {
    let server = organization(450, 2).await;
    let directory = directory(&server.url, Arc::default());
    assert_unavailable(directory.find_member("org-1", "u449").await);
    assert_unavailable(directory.find_member("org-1", "x").await);
}

#[tokio::test]
async fn only_the_first_5000_users_are_searched() {
    let server = organization(5_000, 0).await;
    let exact = directory(&server.url, Arc::default());
    assert_eq!(exact.find_member("org-1", "x").await.unwrap(), None);
    let server = organization(5_001, 0).await;
    let larger = directory(&server.url, Arc::default());
    let found = larger.find_member("org-1", "u4999").await.unwrap();
    assert!(found.is_some());
    assert_unavailable(larger.find_member("org-1", "u5000").await);
}

#[tokio::test]
async fn members_are_remembered_for_a_minute() {
    let server = organization(3, 0).await;
    let clock = Arc::new(FixedClock::default());
    let directory = directory(&server.url, clock.clone());
    let asked = || server.requests().len();
    directory
        .list_org_users("org-1", Some("u"), 1, 50)
        .await
        .unwrap();
    clock.tick(59);
    let found = directory.find_member("org-1", "u2").await.unwrap();
    assert!(found.is_some());
    assert_eq!(asked(), 1);
    // Not for another organization, and not an absence.
    directory.find_member("org-2", "u2").await.unwrap();
    assert_eq!(asked(), 2);
    for _ in 0..2 {
        let missing = directory.find_member("org-1", "x").await.unwrap();
        assert_eq!(missing, None);
    }
    assert_eq!(asked(), 4);
    clock.tick(60);
    directory.find_member("org-1", "u2").await.unwrap();
    assert_eq!(asked(), 5);
}

#[tokio::test]
async fn a_member_seen_as_inactive_is_forgotten() {
    let is_active = Arc::new(AtomicBool::new(true));
    let active = is_active.clone();
    let server = Server::start(move |_| {
        let user = json!({"id": "u1", "is_active": active.load(Ordering::Relaxed)});
        json(200, json!({"members": [user], "total": 1}))
    })
    .await;
    let directory = directory(&server.url, Arc::default());
    let find = async || directory.find_member("org-1", "u1").await.unwrap().unwrap();
    assert!(find().await.is_active);
    is_active.store(false, Ordering::Relaxed);
    directory
        .list_org_users("org-1", None, 1, 50)
        .await
        .unwrap();
    assert!(!find().await.is_active);
}

#[tokio::test]
async fn adapter_maps_provider_errors_to_unavailable() {
    let server = Server::json(403, json!({"detail": "missing directory:read"})).await;
    assert_unavailable(list(&server.url, "org-1", None).await);
}

#[tokio::test]
async fn adapter_maps_network_failures_to_unavailable() {
    assert_unavailable(list(DOWN, "org-1", None).await);
}
