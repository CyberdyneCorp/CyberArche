use crate::support::{Service, id};
use serde_json::json;

#[tokio::test]
async fn webhook_completes_task_and_requires_secret() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Hooked").await;
    let files = format!("/workspaces/{}/knowledge/files", id(&workspace));
    let record = alice.upload(&files, "doc.pdf", b"%PDF", "application/pdf");
    let record = record.await.json();
    let hook = format!("/webhooks/rag/{}", record["task_id"].as_str().unwrap());
    let completed = || json!({"status": "completed"});

    for secret in ["wrong", ""] {
        let caller = service.anonymous().header("x-webhook-secret", secret);
        assert_eq!(caller.post(&hook, completed()).await.status, 401);
    }
    assert_ne!(alice.read(&files).await[0]["status"], "completed");

    let rag = service
        .anonymous()
        .header("x-webhook-secret", "hook-secret");
    assert_eq!(rag.post(&hook, completed()).await.status, 204);
    assert_eq!(alice.read(&files).await[0]["status"], "completed");
}
