use crate::support::{Service, id, pluck};
use serde_json::json;

#[tokio::test]
async fn scheduled_agents_router_crud() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let base = format!("/workspaces/{}/agent/tasks", id(&workspace));
    let new = json!({"name": "Daily", "instruction": "digest", "schedule_cron": "0 9 * * *"});
    let task = alice.create(&base, new).await;
    assert_eq!(task["enabled"], true);
    assert!(task["next_run_at"].is_string());
    assert_eq!(pluck(&alice.read(&base).await, "name"), ["Daily"]);

    let one = format!("{base}/{}", id(&task));
    let disabled = alice.patch(&one, json!({"enabled": false})).await;
    assert_eq!(disabled.json()["enabled"], false);
    assert_eq!(alice.read(&format!("{one}/runs")).await, json!([]));
    assert_eq!(alice.delete(&one).await.status, 204);
}

#[tokio::test]
async fn scheduled_agents_router_rejects_bad_cron() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let path = format!("/workspaces/{}/agent/tasks", id(&workspace));
    let new = json!({"name": "x", "instruction": "y", "schedule_cron": "not-cron"});
    assert_eq!(alice.post(&path, new).await.status, 422);
}
