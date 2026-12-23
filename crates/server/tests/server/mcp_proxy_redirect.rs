//! Regression: behind a proxy that ends TLS, an absolute redirect from `/mcp/`
//! named `http://`. Clients then dropped their token, and every call failed.

use crate::support::{Client, Service};
use cyberarche_mcp::allowed_hosts;
use reqwest::Method;
use serde_json::json;

async fn redirect(url: &str) -> String {
    let client = Client::new(url)
        .header("accept", "application/json, text/event-stream")
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-host", "mcp.example");
    let reply = client.raw(Method::POST, "/mcp/", Some(json!({}))).await;
    if matches!(reply.status, 307 | 308) {
        return reply.header("location").to_owned();
    }
    String::new()
}

#[tokio::test]
async fn redirect_keeps_the_scheme_and_host_of_the_client() {
    let service = Service::start().await;
    assert_eq!(redirect(&service.mcp().await).await, "/mcp");
}

#[test]
fn allowed_hosts_include_loopback_for_health_checks() {
    let hosts = allowed_hosts("mcp.example", 8100).unwrap();
    assert!(hosts.contains(&"mcp.example".to_owned()));
    assert!(hosts.contains(&"127.0.0.1:8100".to_owned()));
}

#[tokio::test]
async fn live_redirect_preserves_the_forwarded_scheme() {
    let Ok(url) = std::env::var("TEST_MCP_URL") else {
        eprintln!("skipped: TEST_MCP_URL is not set");
        return;
    };
    let location = redirect(url.trim_end_matches('/')).await;
    assert!(!location.starts_with("http://"), "{location}");
}
