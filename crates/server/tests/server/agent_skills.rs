use crate::support::{Service, id, pluck};
use serde_json::json;

#[tokio::test]
async fn skills_router_roundtrip_and_instantiate() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let base = format!("/workspaces/{}/agent/skills", id(&workspace));

    let new = json!({
        "name": "Status",
        "instruction": "Summarize for {audience}.",
        "description": "d",
    });
    let skill = alice.create(&base, new).await;
    assert_eq!(skill["variables"], json!(["audience"]));
    assert_eq!(pluck(&alice.read(&base).await, "name"), ["Status"]);

    let skill = format!("{base}/{}", id(&skill));
    let values = json!({"values": {"audience": "execs"}});
    let filled = alice.post(&format!("{skill}/instantiate"), values).await;
    assert_eq!(filled.json()["instruction"], "Summarize for execs.");

    assert_eq!(alice.delete(&skill).await.status, 204);
    assert_eq!(alice.read(&base).await, json!([]));
}
