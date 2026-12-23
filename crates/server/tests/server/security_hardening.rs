//! Security headers, CORS and the login rate limit (security audit F-005, F-006
//! and INFO-1).

use crate::support::{Client, Reply, Service, settings, with_tokens};
use cyberarche_server::{Container, api};
use serde_json::json;

async fn log_in(client: &Client) -> Reply {
    let body = json!({"email": "u@t.io", "password": "pw"});
    client.post("/auth/session", body).await
}

/// The first refused attempt out of 15.
async fn refused(client: &Client) -> Option<Reply> {
    for _ in 0..15 {
        let reply = log_in(client).await;
        if reply.status == 429 {
            return Some(reply);
        }
    }
    None
}

#[tokio::test]
async fn security_headers_present() {
    let service = Service::start().await;
    let reply = service.anonymous().get("/health").await;
    assert_eq!(reply.header("x-frame-options"), "DENY");
    assert_eq!(reply.header("x-content-type-options"), "nosniff");
    let policy = reply.header("content-security-policy");
    assert!(policy.contains("frame-ancestors 'none'"));
    assert!(reply.headers.contains_key("strict-transport-security"));
}

#[tokio::test]
async fn credentialed_wildcard_cors_is_refused_at_startup() {
    let settings = settings(&[("cors_origins", r#"["*"]"#)]);
    let container = Container::build(&settings, with_tokens()).await.unwrap();
    let error = api(&settings, &container).unwrap_err();
    assert!(error.to_string().contains("CORS"));
}

#[tokio::test]
async fn auth_endpoint_is_rate_limited() {
    let service = Service::start().await;
    let reply = refused(&service.anonymous()).await.unwrap();
    assert!(!reply.header("retry-after").is_empty());
}

#[tokio::test]
async fn non_auth_endpoints_are_not_rate_limited() {
    let service = Service::start().await;
    for _ in 0..30 {
        assert_eq!(service.anonymous().get("/health").await.status, 200);
    }
}

/// Regression: every page load refreshes the session, so a limit on that locked
/// users out (incident of 2026-07-17).
#[tokio::test]
async fn refresh_endpoint_is_not_rate_limited() {
    let service = Service::start().await;
    for _ in 0..20 {
        let reply = service.anonymous().act("/auth/session/refresh").await;
        assert_ne!(reply.status, 429);
    }
}

/// Regression: behind the proxy all clients have the same address, so one of
/// them could lock out everyone.
#[tokio::test]
async fn rate_limit_is_keyed_per_client_ip() {
    let service = Service::start().await;
    let from = |address| service.anonymous().header("x-forwarded-for", address);
    assert!(refused(&from("203.0.113.1")).await.is_some());
    assert_eq!(log_in(&from("203.0.113.1")).await.status, 429);
    assert_ne!(log_in(&from("203.0.113.2")).await.status, 429);
}

/// Regression: without them the browser reports a CORS failure, and the web app
/// cannot tell that it should wait (incident of 2026-07-17).
#[tokio::test]
async fn rate_limited_429_still_carries_cors_headers() {
    let service = Service::start().await;
    let origin = "http://localhost:5173";
    let reply = refused(&service.anonymous().header("origin", origin)).await;
    let reply = reply.unwrap();
    assert_eq!(reply.header("access-control-allow-origin"), origin);
}
