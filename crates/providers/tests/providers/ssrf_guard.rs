//! Endpoints of external MCP servers (security audit F-002).

use crate::support::DOWN;
use cyberarche_application::AppError;
use cyberarche_application::ports::mcp::McpClient;
use cyberarche_providers::{EndpointNotAllowed, HttpMcpClient, check_endpoint};
use serde_json::Map;

async fn is_refused(endpoint: &str, allow_private_networks: bool) -> bool {
    match check_endpoint(endpoint, allow_private_networks).await {
        Ok(()) => false,
        Err(error) => error.is::<EndpointNotAllowed>(),
    }
}

fn is_guard_error(error: &AppError) -> bool {
    matches!(error, AppError::Internal(error) if error.is::<EndpointNotAllowed>())
}

#[tokio::test]
async fn internal_targets_are_rejected() {
    let endpoints = [
        "http://169.254.169.254/latest/meta-data/",
        "http://127.0.0.1:8100/",
        "http://localhost/",
        "http://10.0.0.5/",
        "http://172.16.0.1/",
        "http://192.168.1.1/",
        "http://0.0.0.0/",
        "http://224.0.0.1/",
        "http://240.0.0.1/",
        "http://255.255.255.255/",
        "http://198.18.0.1/",
        // Other ways to write 127.0.0.1.
        "http://2130706433/",
        "http://0x7f.1/",
        "http://[::1]/",
        "http://[::]/",
        "http://[::ffff:127.0.0.1]/",
        "http://[::ffff:10.0.0.1]/",
        "http://[64:ff9b::a00:1]/",
        "http://[2002:a00:1::]/",
        "http://[fd00::1]/",
        "http://[fe80::1]/",
        "http://[ff02::1]/",
    ];
    for endpoint in endpoints {
        assert!(is_refused(endpoint, false).await, "{endpoint}");
    }
}

#[tokio::test]
async fn non_http_schemes_are_rejected() {
    for endpoint in ["file:///etc/passwd", "gopher://x/", "ftp://x/"] {
        assert!(is_refused(endpoint, false).await, "{endpoint}");
        assert!(is_refused(endpoint, true).await, "{endpoint}");
    }
}

/// By address, so that the test does not need a name server.
#[tokio::test]
async fn public_https_endpoint_is_allowed() {
    let endpoints = [
        "https://93.184.215.14/mcp/",
        "https://[2606:2800:21f:cb07:6820:80da:af6b:8b2c]/mcp/",
        "https://[2001:4860:4860::8888]/",
    ];
    for endpoint in endpoints {
        check_endpoint(endpoint, false).await.unwrap();
    }
}

#[tokio::test]
async fn private_allowed_when_flag_set() {
    check_endpoint("http://127.0.0.1:8200/", true)
        .await
        .unwrap();
}

#[tokio::test]
async fn missing_host_is_rejected() {
    for endpoint in [
        "https://",
        "https:///",
        "/mcp",
        "",
        "https://nohost.invalid/",
    ] {
        assert!(is_refused(endpoint, false).await, "{endpoint:?}");
    }
}

#[tokio::test]
async fn adapter_guards_internal_endpoint_before_connecting() {
    let client = HttpMcpClient::new(false).unwrap();
    let listed = client.list_tools("http://169.254.169.254/", "").await;
    assert!(is_guard_error(&listed.unwrap_err()));
    let called = client
        .call_tool("http://127.0.0.1:6379/", "", "t", &Map::new())
        .await;
    assert!(is_guard_error(&called.unwrap_err()));
}

/// The connection then fails, but not because of the guard.
#[tokio::test]
async fn adapter_allows_private_when_permitted_flag_set() {
    let client = HttpMcpClient::new(true).unwrap();
    let error = client.list_tools(DOWN, "").await.unwrap_err();
    assert!(!is_guard_error(&error));
}
