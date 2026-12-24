use crate::support::{Service, id, ids, paragraph, pluck};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cyberarche_domain::memberships::Role;
use serde_json::json;

#[tokio::test]
async fn create_document_in_a_teamspace_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let team = alice.teamspace(&alice.workspace("Docs").await).await;
    let document = alice.team_document(&team, "Shared").await;
    assert_eq!(document["teamspace_id"], team["id"]);
}

#[tokio::test]
async fn retitle_document_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let document = alice
        .document(&alice.workspace("Docs").await, "Draft")
        .await;
    let path = format!("/documents/{}", id(&document));
    let changed = alice
        .patch(&format!("{path}/title"), json!({"title": "Final"}))
        .await;
    assert_eq!(changed.status, 200);
    assert_eq!(changed.json()["title"], "Final");
    assert_eq!(alice.read(&path).await["title"], "Final");
}

#[tokio::test]
async fn a_document_carries_the_role_of_the_caller() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Docs").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.team_document(&team, "Shared").await;
    service.grant(&workspace, "bob", Role::Viewer).await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let path = format!("/documents/{}", id(&document));
    let grant = json!({"user_id": "carol", "role": "editor"});
    alice.create(&format!("{path}/grants"), grant).await;

    for (user, role) in [("alice", "owner"), ("bob", "viewer"), ("carol", "editor")] {
        let read = service.user(user).read(&path).await;
        assert_eq!(read["role"], role, "{user}");
        assert_eq!(read["title"], "Shared");
    }
    assert_eq!(service.user("eve").get(&path).await.status, 403);

    let list = format!("/teamspaces/{}/documents", id(&team));
    assert_eq!(alice.read(&list).await, json!([document]));
    assert_eq!(document.get("role"), None);
}

#[tokio::test]
async fn retitle_unknown_document_is_404() {
    let service = Service::start().await;
    let title = json!({"title": "X"});
    let reply = service.alice().patch("/documents/nope/title", title).await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn move_document_over_http_reorders_and_reparents() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Docs").await;
    let one = alice.document(&workspace, "one").await;
    let two = alice.document(&workspace, "two").await;
    let three = alice.document(&workspace, "three").await;

    let to_front = json!({"position": 0});
    let moved = alice
        .post(&format!("/documents/{}/move", id(&three)), to_front)
        .await;
    assert_eq!(moved.status, 200);
    let roots = format!("/documents?workspace_id={}", id(&workspace));
    assert_eq!(
        pluck(&alice.read(&roots).await, "title"),
        ["three", "one", "two"]
    );

    let below = json!({"parent_id": id(&one), "position": 0});
    let nested = alice
        .post(&format!("/documents/{}/move", id(&two)), below)
        .await;
    assert_eq!(nested.json()["parent_id"], one["id"]);
    let children = alice.read(&format!("{roots}&parent_id={}", id(&one))).await;
    assert_eq!(ids(&children), [id(&two)]);
}

#[tokio::test]
async fn document_blocks_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let document = alice
        .document(&alice.workspace("Docs").await, "Content")
        .await;
    alice
        .write(&document, json!([paragraph("b1", "hello")]))
        .await;
    let content = alice
        .read(&format!("/documents/{}/blocks", id(&document)))
        .await;
    assert_eq!(ids(&content["blocks"]), ["b1"]);
}

#[tokio::test]
async fn document_backlinks_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Docs").await;
    let target = alice.document(&workspace, "Target Doc").await;
    let linker = alice.document(&workspace, "Linker").await;
    alice
        .write(&linker, json!([paragraph("b1", "see [[Target Doc]]")]))
        .await;
    let backlinks = alice
        .read(&format!("/documents/{}/backlinks", id(&target)))
        .await;
    assert_eq!(ids(&backlinks), [id(&linker)]);
}

#[tokio::test]
async fn list_snapshots_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let document = alice
        .document(&alice.workspace("Docs").await, "Versioned")
        .await;
    let path = format!("/documents/{}/snapshots", id(&document));
    let content = json!({"blocks": []});
    let first = alice.create(&path, json!({"content": content})).await;
    let vector = BASE64_STANDARD.encode(b"sv");
    let with_vector = json!({"content": content, "state_vector_b64": vector});
    let second = alice.create(&path, with_vector).await;

    let listed = alice.read(&path).await;
    assert_eq!(ids(&listed), [id(&first), id(&second)]);
    assert_eq!(pluck(&listed, "document_id"), [id(&document); 2]);
}

#[tokio::test]
async fn get_unknown_document_is_404_over_http() {
    let service = Service::start().await;
    assert_eq!(service.alice().get("/documents/missing").await.status, 404);
}

#[tokio::test]
async fn document_path_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Docs").await;
    let team = alice.teamspace(&workspace).await;
    let parent = alice.team_document(&team, "Parent").await;
    let child = json!({
        "workspace_id": id(&workspace),
        "title": "Child",
        "parent_id": id(&parent),
        "teamspace_id": id(&team),
    });
    let child = alice.create("/documents", child).await;

    let path = alice.read(&format!("/documents/{}/path", id(&child))).await;
    let kinds = ["workspace", "teamspace", "document", "document"];
    assert_eq!(pluck(&path, "kind"), kinds);
    assert_eq!(pluck(&path, "label"), ["Docs", "Team", "Parent", "Child"]);
}

#[tokio::test]
async fn document_path_unknown_document_is_404_over_http() {
    let service = Service::start().await;
    let reply = service.alice().get("/documents/missing/path").await;
    assert_eq!(reply.status, 404);
}
