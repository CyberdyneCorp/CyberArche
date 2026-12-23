use crate::support::{Client, Service, id, ids, pluck};
use serde_json::{Value, json};

async fn collection(client: &Client, name: &str) -> (Value, String) {
    let workspace = client.workspace("WS").await;
    let path = format!("/workspaces/{}/collections", id(&workspace));
    (client.create(&path, json!({"name": name})).await, path)
}

#[tokio::test]
async fn http_collection_lifecycle() {
    let service = Service::start().await;
    let alice = service.alice();
    let (created, in_workspace) = collection(&alice, "Tasks").await;
    assert_eq!(created["name"], "Tasks");
    assert_eq!(created["views"].as_array().unwrap().len(), 1);
    let base = format!("/collections/{}", id(&created));

    let select = json!({"name": "Status", "type": "select", "options": ["todo", "done"]});
    let changed = alice.create(&format!("{base}/properties"), select).await;
    let property = id(&changed["properties"][0]);

    let row = alice
        .create(&format!("{base}/rows"), json!({"title": "Ship it"}))
        .await;
    let value = json!({"property_id": property, "value": "todo"});
    let patched = alice
        .patch(&format!("{base}/rows/{}", id(&row)), value)
        .await;
    assert_eq!(patched.status, 200);
    assert_eq!(patched.json()["properties"][property], "todo");

    let view = id(&created["views"][0]);
    let rows = alice.read(&format!("{base}/views/{view}/rows")).await;
    assert_eq!(pluck(&rows["rows"], "title"), ["Ship it"]);
    assert_eq!(ids(&alice.read(&in_workspace).await), [id(&created)]);
}

#[tokio::test]
async fn http_reading_requires_access() {
    let service = Service::start().await;
    let (created, _) = collection(&service.alice(), "Secret").await;
    let path = format!("/collections/{}", id(&created));
    assert_eq!(service.user("mallory").get(&path).await.status, 404);
}
