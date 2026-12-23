use crate::support::{DOWN, Server, http};
use cyberarche_application::AppResult;
use cyberarche_application::ports::identity::{Directory, DirectoryPage, DirectoryUser};
use cyberarche_domain::DomainError;
use cyberarche_providers::{AuthConfig, CyberdyneDirectory, StaticToken};
use serde_json::json;
use std::sync::Arc;

async fn list(base_url: &str, org: &str, search: Option<&str>) -> AppResult<DirectoryPage> {
    let config = AuthConfig {
        base_url: base_url.to_owned(),
        ..AuthConfig::default()
    };
    let token = Arc::new(StaticToken("service-token".into()));
    let directory = CyberdyneDirectory::new(&config, http(), token).unwrap();
    directory.list_org_users(org, search, 1, 50).await
}

fn assert_unavailable(result: AppResult<DirectoryPage>) {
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
async fn adapter_treats_an_unknown_org_as_empty() {
    let server = Server::json(404, json!({"detail": "org not found"})).await;
    let page = list(&server.url, "gone", None).await.unwrap();
    assert_eq!((page.users.len(), page.total), (0, 0));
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
