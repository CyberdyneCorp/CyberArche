use crate::support::{Service, id, ids};
use serde_json::{Value, json};

#[tokio::test]
async fn templates_router_roundtrip() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let source = alice.team_document(&team, "Meeting notes").await;
    let base = format!("/workspaces/{}/templates", id(&workspace));

    let new = json!({"name": "Standup", "document_id": id(&source)});
    let template = alice.create(&base, new).await;
    assert_eq!(template["name"], "Standup");
    assert_eq!(template["created_by"], "alice");
    assert_eq!(template["block_count"], 0);
    assert_eq!(ids(&alice.read(&base).await), [id(&template)]);

    let instantiate = format!("{base}/{}/instantiate", id(&template));
    let titled = json!({"title": "Today's standup", "teamspace_id": id(&team)});
    let document = alice.create(&instantiate, titled).await;
    assert_eq!(document["title"], "Today's standup");
    assert_eq!(document["workspace_id"], workspace["id"]);
    assert_eq!(document["teamspace_id"], team["id"]);
    assert_ne!(document["id"], source["id"]);

    let private = alice.create(&instantiate, json!({})).await;
    assert_eq!(private["title"], "Standup");
    assert_eq!(private["teamspace_id"], Value::Null);

    let deleted = alice.delete(&format!("/templates/{}", id(&template))).await;
    assert_eq!(deleted.status, 204);
    assert_eq!(alice.read(&base).await, json!([]));
}

#[tokio::test]
async fn templates_router_error_mapping() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let base = format!("/workspaces/{}/templates", id(&workspace));
    let new = |document: &str| json!({"name": "T", "document_id": document});
    assert_eq!(alice.post(&base, new("missing")).await.status, 404);
    let unknown = alice
        .post(&format!("{base}/missing/instantiate"), json!({}))
        .await;
    assert_eq!(unknown.status, 404);
    assert_eq!(alice.delete("/templates/missing").await.status, 404);

    // A template can only be used in its own workspace.
    let document = alice.document(&workspace, "Doc").await;
    let template = alice.create(&base, new(id(&document))).await;
    let other = alice.workspace("Other").await;
    let (other, template) = (id(&other), id(&template));
    let crossed = format!("/workspaces/{other}/templates/{template}/instantiate");
    assert_eq!(alice.post(&crossed, json!({})).await.status, 404);
}

#[tokio::test]
async fn templates_router_requires_auth_and_membership() {
    let service = Service::start().await;
    let workspace = service.alice().workspace("WS").await;
    let path = format!("/workspaces/{}/templates", id(&workspace));
    assert_eq!(service.anonymous().get(&path).await.status, 401);
    assert_eq!(service.user("mallory").get(&path).await.status, 403);
}
