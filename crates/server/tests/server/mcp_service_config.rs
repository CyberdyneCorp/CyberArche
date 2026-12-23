//! What the MCP role takes from the settings.

use crate::support::{Client, Service, settings, with_tokens};
use cyberarche_mcp::allowed_hosts;
use cyberarche_server::Backend;
use reqwest::Method;

/// Behind a proxy without a configured name, no host may be refused.
#[test]
fn no_allow_list_disables_host_protection() {
    assert_eq!(allowed_hosts("", 8100), None);
    assert_eq!(allowed_hosts(" , ", 8100), None);
}

/// Regression: health checks were refused, so the proxy answered 502.
#[test]
fn allow_list_always_includes_loopback() {
    let hosts = allowed_hosts("mcp.example", 8100).unwrap();
    let expected = [
        "mcp.example",
        "127.0.0.1",
        "localhost",
        "127.0.0.1:8100",
        "localhost:8100",
    ];
    assert_eq!(hosts, expected);
}

#[test]
fn multiple_public_hosts_are_supported() {
    let hosts = allowed_hosts("a.example, b.example", 8100).unwrap();
    assert_eq!(hosts[..2], ["a.example", "b.example"]);
}

#[test]
fn wiring_maps_settings_to_the_composition_root() {
    let settings = settings(&[
        ("backend", "postgres"),
        ("database_url", "postgresql://db"),
        ("auth_base_url", "https://auth.test"),
        ("auth_client_id", "cid"),
        ("auth_client_secret", "sec"),
        ("auth_audience", "aud"),
        ("auth_issuer", "iss.test"),
        ("rag_base_url", "https://rag.test"),
        ("rag_api_token", "rag-token"),
        ("dao_url", "https://dao.test"),
        ("llm_provider", "anthropic"),
        ("llm_model", "claude-sonnet-5"),
        ("llm_api_key", "llm-key"),
        ("llm_base_url", "https://llm.test"),
        ("connector_secret_key", "a-key"),
    ]);
    assert_eq!(settings.backend, Backend::Postgres);
    let read = [
        settings.database_url.as_str(),
        &settings.auth.base_url,
        &settings.auth.client_id,
        &settings.auth.client_secret,
        settings.auth.audience.as_deref().unwrap_or_default(),
        settings.auth.issuer.as_deref().unwrap_or_default(),
        &settings.rag_base_url,
        &settings.rag_api_token,
        &settings.dao_url,
        &settings.llm_provider,
        &settings.llm.model,
        &settings.llm.api_key,
        &settings.llm.base_url,
        &settings.connector_secret_key,
    ];
    let expected = [
        "postgresql://db",
        "https://auth.test",
        "cid",
        "sec",
        "aud",
        "iss.test",
        "https://rag.test",
        "rag-token",
        "https://dao.test",
        "anthropic",
        "claude-sonnet-5",
        "llm-key",
        "https://llm.test",
        "a-key",
    ];
    assert_eq!(read, expected);
}

#[test]
fn wiring_treats_unknown_backends_as_memory() {
    assert_eq!(settings(&[("backend", "sqlite")]).backend, Backend::Memory);
}

async fn health_as(url: &str, host: &str) -> u16 {
    let client = Client::new(url).header("host", host);
    client.raw(Method::GET, "/health", None).await.status
}

async fn initialize(url: &str, header: (&str, &str)) -> u16 {
    let client = Client::new(url)
        .header("accept", "application/json, text/event-stream")
        .header(header.0, header.1);
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        },
    });
    client.raw(Method::POST, "/mcp", Some(request)).await.status
}

#[tokio::test]
async fn serve_without_allow_list_disables_host_protection() {
    let service = Service::start().await;
    let url = service.mcp().await;
    assert_eq!(initialize(&url, ("host", "anything.example")).await, 200);
}

/// Otherwise a web page could reach a local server under a name of its own.
#[tokio::test]
async fn serve_with_allow_list_enables_host_protection() {
    let changes = [("mcp_allowed_hosts", "mcp.example")];
    let service = Service::with(&changes, with_tokens()).await;
    let url = service.mcp().await;
    assert_eq!(initialize(&url, ("host", "mcp.example")).await, 200);
    assert_eq!(initialize(&url, ("host", "127.0.0.1:8100")).await, 200);
    let refused = initialize(&url, ("host", "evil.example")).await;
    assert!((400..500).contains(&refused), "{refused}");
    assert_eq!(health_as(&url, "127.0.0.1:8100").await, 200);

    let foreign = ("origin", "https://evil.example");
    assert!((400..500).contains(&initialize(&url, foreign).await));
}
