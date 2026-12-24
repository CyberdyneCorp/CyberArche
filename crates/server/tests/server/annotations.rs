use crate::support::{Service, blocks_after, edit, id, ids, paragraph};
use cyberarche_domain::memberships::Role;
use serde_json::{Value, json};

/// A document with one block, on which bob is an annotator and carol a viewer.
async fn annotated(service: &Service, text: &str) -> (Value, String) {
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.team_document(&team, "Doc").await;
    alice.write(&document, json!([paragraph("b1", text)])).await;
    service.grant(&workspace, "bob", Role::Annotator).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let path = format!("/documents/{}/annotations", id(&document));
    (document, path)
}

fn quick() -> Value {
    json!({
        "anchor": {"block_id": "b1", "start": 0, "end": 5, "quote": "quick"},
        "colour": "green",
        "note": "why?",
    })
}

#[tokio::test]
async fn annotation_flow_over_http() {
    let service = Service::start().await;
    let (document, path) = annotated(&service, "🙂 the quick fox").await;
    let (bob, carol) = (service.user("bob"), service.user("carol"));
    let created = bob.create(&path, quick()).await;
    assert_eq!(created["document_id"], document["id"]);
    assert_eq!(created["author_id"], "bob");
    assert_eq!(created["colour"], "green");
    assert_eq!(created["note"], "why?");
    let anchor = json!({
        "block_id": "b1", "start": 6, "end": 11,
        "quote": "quick", "prefix": "🙂 the ", "suffix": " fox",
    });
    assert_eq!(created["anchor"], anchor);
    assert!(created["created_at"].is_string());
    assert_eq!(created["created_at"], created["updated_at"]);
    assert_eq!(carol.read(&path).await, json!([created]));

    let one = format!("{path}/{}", id(&created));
    let recoloured = bob.patch(&one, json!({"colour": "pink"})).await;
    assert_eq!(recoloured.status, 200);
    assert_eq!(recoloured.json()["colour"], "pink");
    assert_eq!(recoloured.json()["note"], "why?");
    let cleared = bob.patch(&one, json!({"note": null})).await.json();
    assert_eq!(cleared["note"], Value::Null);
    assert_eq!(cleared["colour"], "pink");

    let alice = service.alice();
    let not_theirs = alice.patch(&one, json!({"note": "mine"})).await;
    assert_eq!(not_theirs.status, 403);
    assert_eq!(carol.delete(&one).await.status, 403);
    assert_eq!(alice.delete(&one).await.status, 204);
    assert_eq!(bob.delete(&one).await.status, 404);
    assert!(ids(&bob.read(&path).await).is_empty());
}

#[tokio::test]
async fn annotation_errors_over_http() {
    let service = Service::start().await;
    let (_, path) = annotated(&service, "the quick fox").await;
    let bob = service.user("bob");
    assert_eq!(service.anonymous().get(&path).await.status, 401);
    assert_eq!(service.user("mallory").get(&path).await.status, 404);
    let refused = service.user("carol").post(&path, quick()).await;
    assert_eq!(refused.status, 403);

    let with = |field: &str, value: Value| {
        let mut body = quick();
        body[field] = value;
        body
    };
    let gone = json!({"block_id": "b1", "start": 0, "end": 4, "quote": "slow"});
    let conflict = bob.post(&path, with("anchor", gone)).await;
    assert_eq!(conflict.status, 409);
    assert_eq!(conflict.json()["error"], "Conflict");
    let negative = json!({"block_id": "b1", "start": -1, "end": 4, "quote": "quick"});
    for invalid in [
        with("colour", json!("red")),
        with("note", json!("x".repeat(8 * 1024 + 1))),
        with("note", json!("a\0b")),
        with("anchor", negative),
        with("anchor", Value::Null),
    ] {
        assert_eq!(bob.post(&path, invalid).await.status, 422);
    }
    assert_eq!(bob.read(&path).await, json!([]));
}

#[tokio::test]
async fn open_clients_are_told_that_annotations_changed() {
    let service = Service::start().await;
    let (document, path) = annotated(&service, "the quick fox").await;
    let mut reader = service.sync(&document, "carol").await;
    assert_eq!(reader.notice().await["type"], "access");
    reader.update().await;
    service.user("bob").create(&path, quick()).await;
    // Nothing about the document came before it.
    let expected = json!({"type": "annotations_changed"});
    assert_eq!(reader.notice().await, expected);

    let mut owner = service.sync(&document, "alice").await;
    owner.update().await;
    owner.send_update(&edit("b2", "next")).await;
    assert_eq!(blocks_after(&[&reader.update().await])[0].0, "b2");
}
