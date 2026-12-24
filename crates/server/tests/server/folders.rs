use crate::support::{Client, Service, id, ids, paragraph, pluck};
use cyberarche_domain::memberships::Role;
use serde_json::{Value, json};
use std::collections::HashSet;

async fn folder(client: &Client, workspace: &Value, body: Value) -> Value {
    let path = format!("/workspaces/{}/folders", id(workspace));
    client.create(&path, body).await
}

async fn place(client: &Client, document: &Value, location: Value) -> Value {
    let path = format!("/documents/{}/location", id(document));
    let reply = client.post(&path, location).await;
    assert_eq!(reply.status, 200);
    reply.json()
}

/// A folder of a new teamspace, both in a new workspace.
async fn team_folder(client: &Client) -> (Value, Value, Value) {
    let workspace = client.workspace("WS").await;
    let team = client.teamspace(&workspace).await;
    let body = json!({"name": "Box", "teamspace_id": id(&team)});
    let folder = folder(client, &workspace, body).await;
    (workspace, team, folder)
}

#[tokio::test]
async fn nested_folder_created_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, team, parent) = team_folder(&alice).await;
    let body = json!({"name": "Child", "parent_folder_id": id(&parent)});
    let child = folder(&alice, &workspace, body).await;
    assert_eq!(child["parent_folder_id"], parent["id"]);
    assert_eq!(child["teamspace_id"], team["id"]);
}

#[tokio::test]
async fn rename_folder_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let old = folder(&alice, &workspace, json!({"name": "Old"})).await;
    let path = format!("/folders/{}", id(&old));
    let renamed = alice.patch(&path, json!({"name": "New"})).await;
    assert_eq!(renamed.status, 200);
    assert_eq!(renamed.json()["name"], "New");
    let listed = alice
        .read(&format!("/workspaces/{}/folders", id(&workspace)))
        .await;
    assert_eq!(pluck(&listed, "name"), ["New"]);
}

/// The answer does not tell that the folder exists.
#[tokio::test]
async fn rename_folder_is_tenant_isolated_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let mine = folder(&alice, &workspace, json!({"name": "Mine"})).await;
    let path = format!("/folders/{}", id(&mine));
    let stolen = json!({"name": "Stolen"});
    assert_eq!(
        service.user("mallory").patch(&path, stolen).await.status,
        404
    );
}

#[tokio::test]
async fn delete_folder_over_http_trashes_its_documents() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, team, folder) = team_folder(&alice).await;
    let document = alice.team_document(&team, "Doc").await;
    place(&alice, &document, json!({"folder_id": id(&folder)})).await;

    let deleted = alice.delete(&format!("/folders/{}", id(&folder))).await;
    assert_eq!(deleted.status, 204);
    let base = format!("/workspaces/{}", id(&workspace));
    assert_eq!(alice.read(&format!("{base}/folders")).await, json!([]));
    assert_eq!(
        ids(&alice.read(&format!("{base}/trash")).await),
        [id(&document)]
    );
}

#[tokio::test]
async fn folder_graph_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, team, folder) = team_folder(&alice).await;
    let alpha = alice.team_document(&team, "Alpha").await;
    let beta = alice.team_document(&team, "Beta").await;
    for document in [&alpha, &beta] {
        place(&alice, document, json!({"folder_id": id(&folder)})).await;
    }
    alice
        .write(&alpha, json!([paragraph("b1", "see [[Beta]]")]))
        .await;

    let graph = alice.read(&format!("/folders/{}/graph", id(&folder))).await;
    let nodes: HashSet<_> = ids(&graph["nodes"]).into_iter().collect();
    assert_eq!(nodes, HashSet::from([id(&alpha), id(&beta)]));
    let edge = json!({
        "source": id(&alpha),
        "target": id(&beta),
        "type": "links_to",
        "confidence": 100,
        "evidence": "",
        "inferred": false,
    });
    assert_eq!(graph["edges"], json!([edge]));
}

#[tokio::test]
async fn folder_inferred_graph_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, team, folder) = team_folder(&alice).await;
    let document = alice.team_document(&team, "Solo").await;
    place(&alice, &document, json!({"folder_id": id(&folder)})).await;
    let graph = alice
        .read(&format!("/folders/{}/graph/inferred", id(&folder)))
        .await;
    assert_eq!(ids(&graph["nodes"]), [id(&document)]);
    assert_eq!(graph["edges"], json!([]));
}

#[tokio::test]
async fn place_document_in_teamspace_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.document(&workspace, "Loose").await;
    let placed = place(&alice, &document, json!({"teamspace_id": id(&team)})).await;
    assert_eq!(placed["teamspace_id"], team["id"]);
    assert_eq!(placed["folder_id"], Value::Null);
}

#[tokio::test]
async fn place_document_back_to_private_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.team_document(&team, "Shared").await;
    let placed = place(&alice, &document, json!({})).await;
    assert_eq!(placed["teamspace_id"], Value::Null);
    assert_eq!(placed["folder_id"], Value::Null);
    let private = alice
        .read(&format!("/workspaces/{}/private", id(&workspace)))
        .await;
    assert!(ids(&private).contains(&id(&document)));
}

#[tokio::test]
async fn folder_moves_with_its_documents_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, team, shared) = team_folder(&alice).await;
    let mine = folder(&alice, &workspace, json!({"name": "Mine"})).await;
    assert_eq!(mine["owner_id"], "alice");
    assert_eq!(shared["owner_id"], Value::Null);
    let new = json!({
        "workspace_id": id(&workspace),
        "title": "In one step",
        "folder_id": id(&mine),
    });
    let document = alice.create("/documents", new).await;
    assert_eq!(document["folder_id"], mine["id"]);
    assert_eq!(document["owner_id"], "alice");

    let location = format!("/folders/{}/location", id(&mine));
    let moved = alice
        .post(&location, json!({"parent_folder_id": id(&shared)}))
        .await;
    assert_eq!(moved.status, 200);
    assert_eq!(moved.json()["parent_folder_id"], shared["id"]);
    assert_eq!(moved.json()["teamspace_id"], team["id"]);
    assert_eq!(moved.json()["owner_id"], Value::Null);
    let read = alice.read(&format!("/documents/{}", id(&document))).await;
    assert_eq!(read["teamspace_id"], team["id"]);
    assert_eq!(read["owner_id"], Value::Null);

    let itself = json!({"parent_folder_id": id(&mine)});
    assert_eq!(alice.post(&location, itself).await.status, 422);
    let both = json!({"parent_folder_id": id(&shared), "teamspace_id": id(&team)});
    assert_eq!(alice.post(&location, both).await.status, 422);
    let mallory = service.user("mallory");
    assert_eq!(mallory.post(&location, json!({})).await.status, 404);
    let private = alice.post(&location, json!({})).await.json();
    assert_eq!(private["parent_folder_id"], Value::Null);
    assert_eq!(private["owner_id"], "alice");
}

/// The web app creates first and files the new document with a second request.
#[tokio::test]
async fn filing_in_two_requests_still_works_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (workspace, team, folder) = team_folder(&alice).await;
    let bob = service.user("bob");
    service.grant(&workspace, "bob", Role::Editor).await;
    let parent = bob.team_document(&team, "Parent").await;
    let location = json!({"folder_id": id(&folder)});
    place(&bob, &parent, location.clone()).await;
    let child = json!({
        "workspace_id": id(&workspace),
        "title": "",
        "parent_id": id(&parent),
        "teamspace_id": id(&team),
    });
    let child = bob.create("/documents", child).await;
    let placed = place(&bob, &child, location).await;
    assert_eq!(placed["folder_id"], folder["id"]);
    assert_eq!(placed["parent_id"], parent["id"]);
}

#[tokio::test]
async fn search_documents_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    alice.document(&workspace, "Calculus Notes").await;
    alice.document(&workspace, "Algebra").await;
    let path = format!("/workspaces/{}/search", id(&workspace));

    let found = alice.read(&format!("{path}?q=calc")).await;
    assert_eq!(pluck(&found, "title"), ["Calculus Notes"]);
    let everything = alice.read(&path).await;
    let mut titles = pluck(&everything, "title");
    titles.sort_unstable();
    assert_eq!(titles, ["Algebra", "Calculus Notes"]);
    let capped = alice.read(&format!("{path}?limit=1")).await;
    assert_eq!(capped.as_array().unwrap().len(), 1);
}
