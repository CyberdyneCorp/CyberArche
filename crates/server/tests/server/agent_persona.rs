use crate::support::{Client, Service, id, pluck};
use serde_json::{Value, json};

async fn agent_path(client: &Client) -> String {
    format!("/workspaces/{}/agent", id(&client.workspace("WS").await))
}

#[tokio::test]
async fn persona_router_instructions_and_memories_roundtrip() {
    let service = Service::start().await;
    let alice = service.alice();
    let base = agent_path(&alice).await;

    let instructions = format!("{base}/instructions");
    let shared = json!({"scope": "workspace", "text": "Be concise."});
    assert_eq!(alice.put(&instructions, shared).await.status, 204);
    let read = alice.read(&instructions).await;
    assert_eq!(read["workspace"], "Be concise.");
    assert_eq!(read["personal"], Value::Null);

    let memories = format!("{base}/memories");
    let created = alice
        .create(&memories, json!({"text": "We use pytest."}))
        .await;
    assert_eq!(
        pluck(&alice.read(&memories).await, "text"),
        ["We use pytest."]
    );

    let deleted = alice.delete(&format!("{memories}/{}", id(&created))).await;
    assert_eq!(deleted.status, 204);
    assert_eq!(alice.read(&memories).await, json!([]));
}

#[tokio::test]
async fn persona_router_rejects_a_secret_memory() {
    let service = Service::start().await;
    let alice = service.alice();
    let path = format!("{}/memories", agent_path(&alice).await);
    let secret = json!({"text": "token=ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"});
    assert_eq!(alice.post(&path, secret).await.status, 422);
}

#[tokio::test]
async fn persona_router_denies_a_non_member() {
    let service = Service::start().await;
    let path = format!("{}/instructions", agent_path(&service.alice()).await);
    let body = json!({"scope": "workspace", "text": "mine now"});
    assert_eq!(service.user("mallory").put(&path, body).await.status, 403);
}
