//! The login endpoints (security audit F-004).

use crate::support::{Client, Service, with_tokens};
use crate::upstream::Server;
use serde_json::json;

async fn service_with(status: u16, tokens: serde_json::Value) -> (Service, Server) {
    let auth = Server::json(status, tokens).await;
    let service = Service::with(&[("auth_base_url", &auth.url)], with_tokens()).await;
    (service, auth)
}

fn with_cookie(service: &Service) -> Client {
    let cookie = "cyberarche_refresh=r-token";
    service.anonymous().header("cookie", cookie)
}

fn login() -> serde_json::Value {
    json!({"email": "u@t.io", "password": "pw"})
}

#[tokio::test]
async fn session_endpoint_unconfigured_returns_404() {
    let service = Service::start().await;
    let reply = service.anonymous().post("/auth/session", login()).await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn refresh_endpoint_unconfigured_returns_404() {
    let service = Service::start().await;
    let body = json!({"refresh_token": "r-token"});
    let reply = service
        .anonymous()
        .post("/auth/session/refresh", body)
        .await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn session_login_returns_access_only_and_sets_refresh_cookie() {
    let tokens = json!({"access_token": "a-token", "refresh_token": "r-token"});
    let (service, auth) = service_with(200, tokens).await;
    let reply = service.anonymous().post("/auth/session", login()).await;

    assert_eq!(reply.status, 200);
    assert_eq!(auth.request().path, "/api/v1/auth/login");
    let expected = json!({"access_token": "a-token", "token_type": "bearer"});
    assert_eq!(reply.json(), expected);
    let cookie = reply.header("set-cookie");
    assert!(cookie.contains("cyberarche_refresh=r-token"));
    let cookie = cookie.to_lowercase();
    for attribute in ["httponly", "samesite=strict", "path=/api/v1/auth/session"] {
        assert!(cookie.contains(attribute), "{cookie}");
    }
}

#[tokio::test]
async fn session_refresh_reads_cookie_and_rotates_it() {
    let tokens = json!({"access_token": "a2", "refresh_token": "r2"});
    let (service, auth) = service_with(200, tokens).await;
    let reply = with_cookie(&service).act("/auth/session/refresh").await;

    assert_eq!(reply.status, 200);
    let sent = auth.request();
    assert_eq!(sent.path, "/api/v1/auth/refresh");
    assert_eq!(sent.json()["refresh_token"], "r-token");
    let expected = json!({"access_token": "a2", "token_type": "bearer"});
    assert_eq!(reply.json(), expected);
    assert!(reply.header("set-cookie").contains("cyberarche_refresh=r2"));
}

#[tokio::test]
async fn session_refresh_without_cookie_is_401() {
    let tokens = json!({"access_token": "x", "refresh_token": "y"});
    let (service, _auth) = service_with(200, tokens).await;
    let reply = service.anonymous().act("/auth/session/refresh").await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn session_logout_clears_the_refresh_cookie() {
    let service = Service::start().await;
    let reply = with_cookie(&service).act("/auth/session/logout").await;
    assert_eq!(reply.status, 204);
    let cookie = reply.header("set-cookie").to_lowercase();
    assert!(cookie.contains("cyberarche_refresh="));
    assert!(cookie.contains("max-age=0") || cookie.contains("expires="));
}

#[tokio::test]
async fn session_bad_credentials_over_http_is_401() {
    let (service, _auth) = service_with(401, json!({"detail": "nope"})).await;
    let reply = service.anonymous().post("/auth/session", login()).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.json()["error"], "NotAuthenticated");
}

#[tokio::test]
async fn session_rejects_malformed_email() {
    let (service, auth) = service_with(200, json!({})).await;
    let body = json!({"email": "not-an-email", "password": "pw"});
    let reply = service.anonymous().post("/auth/session", body).await;
    assert_eq!(reply.status, 422);
    assert!(auth.requests().is_empty());
}
