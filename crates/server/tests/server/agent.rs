use crate::support::{Service, id, paragraph};
use serde_json::json;

#[tokio::test]
async fn agent_block_endpoints_replace_and_delete() {
    let service = Service::start().await;
    let alice = service.alice();
    let document = alice.document(&alice.workspace("WS").await, "D").await;
    alice
        .write(&document, json!([paragraph("b1", "old")]))
        .await;

    let block = format!("/documents/{}/agent/blocks/b1", id(&document));
    let replaced = alice.patch(&block, json!({"text": "new text"})).await;
    assert_eq!(replaced.status, 200);
    assert_eq!(alice.delete(&block).await.status, 204);
    assert_eq!(alice.delete(&block).await.status, 404);
}
