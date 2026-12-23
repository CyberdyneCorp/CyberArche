use crate::support::{Service, id, ids};
use serde_json::json;

#[tokio::test]
async fn teamspace_and_favorite_http_flow() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let teamspaces = format!("/workspaces/{}/teamspaces", id(&workspace));
    let new = json!({"name": "Tessera", "icon": "T"});
    let team = alice.create(&teamspaces, new).await;
    let document = alice.team_document(&team, "Team doc").await;
    assert_eq!(document["teamspace_id"], team["id"]);
    let listed = alice
        .read(&format!("/teamspaces/{}/documents", id(&team)))
        .await;
    assert_eq!(ids(&listed), [id(&document)]);

    let favorite = json!({"document_id": id(&document)});
    assert_eq!(alice.post("/favorites", favorite).await.status, 204);
    assert_eq!(ids(&alice.read("/favorites").await), [id(&document)]);

    let mallory = service.user("mallory");
    assert_eq!(mallory.read("/favorites").await, json!([]));
    assert_eq!(mallory.read(&teamspaces).await, json!([]));
}
