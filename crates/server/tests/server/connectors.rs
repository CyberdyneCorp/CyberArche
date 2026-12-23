use crate::support::{Service, id, ids, pluck, with_tokens};
use cyberarche_application::memory::ScriptedMcpClient;
use cyberarche_application::ports::llm::ToolSpec;
use cyberarche_server::Overrides;
use serde_json::json;
use std::sync::Arc;

const ENDPOINT: &str = "https://tools.example/mcp";

async fn start() -> Service {
    let client = ScriptedMcpClient::default();
    let search = ToolSpec {
        name: "search".to_owned(),
        description: "Search things".to_owned(),
        parameters: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
    };
    client.serve(ENDPOINT, vec![search]);
    let overrides = Overrides {
        mcp_client: Some(Arc::new(client)),
        ..with_tokens()
    };
    Service::with(&[], overrides).await
}

async fn connectors_path(service: &Service) -> String {
    let workspace = service.alice().workspace("WS").await;
    format!("/workspaces/{}/connectors", id(&workspace))
}

#[tokio::test]
async fn connectors_router_roundtrip() {
    let service = start().await;
    let alice = service.alice();
    let base = connectors_path(&service).await;
    let new = json!({"name": "Example Tools", "endpoint": ENDPOINT, "credentials": "s3cret"});
    let created = alice.create(&base, new).await;
    assert_eq!(created["name"], "Example Tools");
    assert_eq!(created["slug"], "example-tools");
    assert_eq!(created["endpoint"], ENDPOINT);
    assert_eq!(created["enabled"], true);
    assert_eq!(created["created_by"], "alice");
    assert!(!created.to_string().contains("s3cret"));
    assert_eq!(ids(&alice.read(&base).await), [id(&created)]);

    let tools_path = format!("{base}/tools");
    let tools = alice.read(&tools_path).await;
    assert_eq!(pluck(&tools, "name"), ["example-tools__search"]);
    assert!(pluck(&tools, "description")[0].contains("Search things"));

    let one = format!("{base}/{}", id(&created));
    let disabled = alice.patch(&one, json!({"enabled": false})).await;
    assert_eq!(disabled.status, 200);
    assert_eq!(disabled.json()["enabled"], false);
    assert_eq!(alice.read(&tools_path).await, json!([]));

    assert_eq!(alice.delete(&one).await.status, 204);
    assert_eq!(alice.read(&base).await, json!([]));
}

#[tokio::test]
async fn connectors_router_document_scoped_registration() {
    let service = start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "Doc").await;
    let base = format!("/workspaces/{}/connectors", id(&workspace));
    let new = json!({"name": "Scoped", "endpoint": ENDPOINT, "document_id": id(&document)});
    alice.create(&base, new).await;
    // Its tools are only offered within that document.
    assert_eq!(alice.read(&format!("{base}/tools")).await, json!([]));
}

#[tokio::test]
async fn connectors_router_error_mapping() {
    let service = start().await;
    let alice = service.alice();
    let base = connectors_path(&service).await;
    let unreachable = json!({"name": "Ghost", "endpoint": "https://nowhere.example"});
    assert_eq!(alice.post(&base, unreachable).await.status, 422);

    alice
        .create(&base, json!({"name": "Alpha", "endpoint": ENDPOINT}))
        .await;
    let duplicate = json!({"name": "alpha", "endpoint": ENDPOINT});
    assert_eq!(alice.post(&base, duplicate).await.status, 409);

    let missing = format!("{base}/missing");
    let disable = json!({"enabled": false});
    assert_eq!(alice.patch(&missing, disable).await.status, 404);
    assert_eq!(alice.delete(&missing).await.status, 404);
}

#[tokio::test]
async fn connectors_router_requires_auth_and_membership() {
    let service = start().await;
    let base = connectors_path(&service).await;
    assert_eq!(service.anonymous().get(&base).await.status, 401);
    let new = json!({"name": "Alpha", "endpoint": ENDPOINT});
    assert_eq!(service.user("mallory").post(&base, new).await.status, 403);
}
