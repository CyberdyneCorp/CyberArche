use crate::support::{Mcp, Service, Socket, id};
use serde_json::{Value, json};

#[tokio::test]
async fn api_key_authenticates_http_and_mcp_like_surfaces() {
    let service = Service::start().await;
    let alice = service.alice();
    let key = alice.create("/api-keys", json!({"name": "Claude"})).await;
    let secret = key["secret"].as_str().unwrap();
    assert!(secret.starts_with("cak_"));
    let listed = alice.read("/api-keys").await;
    assert_eq!(listed[0].get("secret"), None);

    let with_key = service.anonymous().bearer(secret);
    let workspace = with_key.workspace("Via Key").await;
    let document = with_key.document(&workspace, "Key Doc").await;
    let mut socket = Socket::open(&service.url, id(&document), Some(secret)).await;
    socket.update().await;
    let mcp = Mcp::new(&service.mcp().await).authorization(&format!("Bearer {secret}"));
    let workspaces: Value = mcp.call("list_workspaces", json!({})).await.unwrap();
    assert_eq!(workspaces["result"][0]["name"], "Via Key");

    alice.delete(&format!("/api-keys/{}", id(&key))).await;
    assert_eq!(with_key.get("/workspaces").await.status, 401);
    assert!(mcp.call("list_workspaces", json!({})).await.is_err());
}
