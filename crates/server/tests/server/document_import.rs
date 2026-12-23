use crate::support::{Service, id};
use serde_json::Value;

#[tokio::test]
async fn import_endpoint_returns_created_documents() {
    let service = Service::start().await;
    let alice = service.alice();
    let path = format!("/workspaces/{}/import", id(&alice.workspace("WS").await));
    let markdown = b"# Project Plan\n\nIntro paragraph.\n\n- milestone one\n- milestone two";
    let reply = alice
        .upload(&path, "plan.md", markdown, "text/markdown")
        .await;
    assert_eq!(reply.status, 201);
    let created = reply.json();
    assert_eq!(created.as_array().unwrap().len(), 1);
    assert_eq!(created[0]["title"], "Project Plan");
    assert_eq!(created[0]["parent_id"], Value::Null);
}
