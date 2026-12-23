//! Authentication, tenants and the main flows over HTTP.

use crate::support::{Client, Service, blocks_after, id, ids, paragraph, pluck};
use serde_json::{Value, json};
use std::collections::HashSet;

fn by_id<'a>(list: &'a Value, wanted: &str) -> &'a Value {
    let mut items = list.as_array().unwrap().iter();
    items.find(|item| item["id"] == wanted).unwrap()
}

#[tokio::test]
async fn requests_without_token_get_401_before_any_use_case() {
    let service = Service::start().await;
    let anonymous = service.anonymous();
    assert_eq!(anonymous.get("/workspaces").await.status, 401);
    let new = json!({"name": "X"});
    assert_eq!(anonymous.post("/workspaces", new).await.status, 401);
    // Not even the body is looked at.
    assert_eq!(anonymous.post("/workspaces", json!([])).await.status, 401);
}

#[tokio::test]
async fn invalid_token_gets_401() {
    let service = Service::start().await;
    let forged = service.anonymous().bearer("forged-token");
    assert_eq!(forged.get("/workspaces").await.status, 401);
}

/// A tenant in the body is ignored (auth-integration spec).
#[tokio::test]
async fn tenant_comes_from_claims_not_body() {
    let service = Service::start().await;
    let spoofed = json!({"name": "Spoofed", "tenant_id": "globex"});
    service.alice().create("/workspaces", spoofed).await;
    assert_eq!(service.user("mallory").read("/workspaces").await, json!([]));
}

#[tokio::test]
async fn content_search_endpoint_returns_title_and_content_hits() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Eng").await;
    let titled = alice.document(&workspace, "Roadmap").await;
    let filled = alice.document(&workspace, "Untitled").await;
    let text = "the roadmap ships in Q3";
    alice.write(&filled, json!([paragraph("b1", text)])).await;

    let path = format!("/workspaces/{}/search/content?q=roadmap", id(&workspace));
    let hits = alice.read(&path).await;
    assert_eq!(by_id(&hits, id(&titled))["field"], "title");
    let hit = by_id(&hits, id(&filled));
    assert_eq!(hit["field"], "content");
    assert!(hit["snippet"].as_str().unwrap().contains("roadmap"));
}

async fn live_blocks(service: &Service, document: &Value) -> Vec<String> {
    let state = service.sync(document, "alice").await.update().await;
    let blocks = blocks_after(&[&state]).into_iter();
    blocks.map(|(id, _)| id).collect()
}

#[tokio::test]
async fn vertical_flow_workspace_document_snapshot_trash_restore() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Eng").await;
    let parent = alice.document(&workspace, "RFC-1").await;
    let appendix = json!({
        "workspace_id": id(&workspace),
        "title": "Appendix",
        "parent_id": id(&parent),
    });
    let child = alice.create("/documents", appendix).await;
    let (workspace, parent_id) = (id(&workspace), id(&parent));
    let children = format!("/documents?workspace_id={workspace}&parent_id={parent_id}");
    assert_eq!(ids(&alice.read(&children).await), [id(&child)]);

    let blocks = json!([paragraph("b1", "hello")]);
    alice.write(&parent, blocks.clone()).await;
    let snapshots = format!("/documents/{parent_id}/snapshots");
    let snapshot = alice
        .create(&snapshots, json!({"content": {"blocks": blocks}}))
        .await;
    alice.write(&parent, json!([paragraph("b2", "bye")])).await;
    assert_eq!(live_blocks(&service, &parent).await, ["b1", "b2"]);

    let restored = alice
        .act(&format!("{snapshots}/{}/restore", id(&snapshot)))
        .await;
    assert_eq!(restored.json()["restored_from"], snapshot["id"]);
    assert_eq!(live_blocks(&service, &parent).await, ["b1"]);

    let child = format!("/documents/{}", id(&child));
    assert_eq!(alice.delete(&child).await.json()["trashed"], true);
    let restored = alice.act(&format!("{child}/restore")).await;
    assert_eq!(restored.json()["trashed"], false);

    // The answer does not tell that the document exists.
    let mallory = service.user("mallory");
    let foreign = mallory.get(&format!("/documents/{parent_id}")).await;
    assert_eq!(foreign.status, 404);
}

#[tokio::test]
async fn snapshot_label_diff_and_rename_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let document = alice
        .document(&alice.workspace("History").await, "Notes")
        .await;
    let blocks = json!([paragraph("b1", "hello")]);
    alice.write(&document, blocks.clone()).await;
    let base = format!("/documents/{}/snapshots", id(&document));
    let new = json!({"content": {"blocks": blocks}, "label": "Draft"});
    let snapshot = alice.create(&base, new).await;
    assert_eq!(snapshot["label"], "Draft");

    let one = format!("{base}/{}", id(&snapshot));
    let renamed = alice.patch(&one, json!({"label": "Reviewed"})).await;
    assert_eq!(renamed.json()["label"], "Reviewed");
    assert_eq!(alice.read(&base).await[0]["label"], "Reviewed");

    alice
        .write(&document, json!([paragraph("b2", "world")]))
        .await;
    let diff = alice
        .read(&format!("{base}/diff?from={}", id(&snapshot)))
        .await;
    assert_eq!(ids(&diff["added"]), ["b2"]);
    assert_eq!(diff["removed"], json!([]));
}

#[tokio::test]
async fn purge_removes_a_trashed_document_and_its_children_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Purge").await;
    let parent = alice.document(&workspace, "Parent").await;
    let child = json!({
        "workspace_id": id(&workspace),
        "title": "Child",
        "parent_id": id(&parent),
    });
    let child = alice.create("/documents", child).await;
    let path = format!("/documents/{}", id(&parent));
    assert_eq!(alice.delete(&path).await.json()["trashed"], true);

    let purged = alice.delete(&format!("{path}/trash")).await;
    assert_eq!(purged.status, 200);
    let purged: HashSet<String> = serde_json::from_value(purged.json()["purged"].clone()).unwrap();
    let expected = [&parent, &child].map(|document| id(document).to_owned());
    assert_eq!(purged, HashSet::from(expected));

    assert_eq!(alice.act(&format!("{path}/restore")).await.status, 404);
    let child = alice.get(&format!("/documents/{}", id(&child))).await;
    assert_eq!(child.status, 404);
}

#[tokio::test]
async fn a_live_document_cannot_be_purged_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let document = alice
        .document(&alice.workspace("Live").await, "Alive")
        .await;
    let path = format!("/documents/{}", id(&document));
    assert_eq!(alice.delete(&format!("{path}/trash")).await.status, 422);
    assert_eq!(alice.get(&path).await.status, 200);
}

#[tokio::test]
async fn folders_and_private_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let base = format!("/workspaces/{}", id(&workspace));
    let new = json!({"name": "Research", "teamspace_id": id(&team)});
    let folder = alice.create(&format!("{base}/folders"), new).await;
    assert_eq!(folder["teamspace_id"], team["id"]);
    assert_eq!(
        ids(&alice.read(&format!("{base}/folders")).await),
        [id(&folder)]
    );

    let mine = alice.document(&workspace, "Mine").await;
    alice.team_document(&team, "Shared").await;
    assert_eq!(
        ids(&alice.read(&format!("{base}/private")).await),
        [id(&mine)]
    );

    let location = format!("/documents/{}/location", id(&mine));
    let placed = alice
        .post(&location, json!({"folder_id": id(&folder)}))
        .await;
    assert_eq!(placed.json()["teamspace_id"], team["id"]);
    assert_eq!(placed.json()["folder_id"], folder["id"]);
    let in_folder = alice
        .read(&format!("/folders/{}/documents", id(&folder)))
        .await;
    assert_eq!(ids(&in_folder), [id(&mine)]);

    // Without the folder, the sidebar would show the document twice.
    let in_team = alice
        .read(&format!("/teamspaces/{}/documents", id(&team)))
        .await;
    assert_eq!(by_id(&in_team, id(&mine))["folder_id"], folder["id"]);
}

#[tokio::test]
async fn delete_teamspace_over_http_moves_documents_to_trash() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.team_document(&team, "In team").await;
    let deleted = alice.delete(&format!("/teamspaces/{}", id(&team))).await;
    assert_eq!(deleted.status, 204);

    let base = format!("/workspaces/{}", id(&workspace));
    assert_eq!(alice.read(&format!("{base}/teamspaces")).await, json!([]));
    assert_eq!(
        ids(&alice.read(&format!("{base}/trash")).await),
        [id(&document)]
    );
    let restored = alice
        .act(&format!("/documents/{}/restore", id(&document)))
        .await;
    assert_eq!(restored.json()["trashed"], false);
    assert_eq!(restored.json()["teamspace_id"], Value::Null);
}

/// A collection with the select property `Status`.
struct Tasks {
    path: String,
    property: String,
    view: String,
}

async fn tasks(client: &Client) -> Tasks {
    let workspace = client.workspace("WS").await;
    let path = format!("/workspaces/{}/collections", id(&workspace));
    let collection = client.create(&path, json!({"name": "Tasks"})).await;
    let path = format!("/collections/{}", id(&collection));
    let select = json!({"name": "Status", "type": "select", "options": ["Todo", "Done"]});
    let changed = client.create(&format!("{path}/properties"), select).await;
    let mut properties = changed["properties"].as_array().unwrap().iter();
    let property = properties.find(|property| property["name"] == "Status");
    Tasks {
        view: id(&collection["views"][0]).to_owned(),
        property: id(property.unwrap()).to_owned(),
        path,
    }
}

/// Regression: a dropped `group_by` silently reset the board on reload.
#[tokio::test]
async fn update_view_persists_group_by_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let tasks = tasks(&alice).await;
    let view = format!("{}/views/{}", tasks.path, tasks.view);
    let grouping = async || {
        let collection = alice.read(&tasks.path).await;
        by_id(&collection["views"], &tasks.view)["group_by"].clone()
    };

    let updated = alice
        .patch(&view, json!({"group_by": tasks.property}))
        .await;
    assert_eq!(updated.json()["group_by"], tasks.property);
    assert_eq!(grouping().await, tasks.property);

    alice.patch(&view, json!({"name": "Board"})).await;
    assert_eq!(grouping().await, tasks.property);
    alice.patch(&view, json!({"group_by": null})).await;
    assert_eq!(grouping().await, Value::Null);
}

#[tokio::test]
async fn bulk_row_actions_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let tasks = tasks(&alice).await;
    let rows_path = format!("{}/rows", tasks.path);
    let mut rows = Vec::new();
    for title in ["A", "B", "C"] {
        rows.push(alice.create(&rows_path, json!({"title": title})).await);
    }
    let selected = json!([id(&rows[0]), id(&rows[1])]);

    let change = json!({"ids": selected, "property_id": tasks.property, "value": "Done"});
    let set = alice.post(&format!("{rows_path}/bulk-set"), change).await;
    assert_eq!(set.status, 200);
    assert_eq!(set.json(), json!({"updated": 2}));
    let view = format!("{}/views/{}/rows", tasks.path, tasks.view);
    let listed = alice.read(&view).await;
    let status = |row: &Value| {
        let row = by_id(&listed["rows"], id(row));
        row["properties"][&tasks.property]
            .as_str()
            .unwrap_or("")
            .to_owned()
    };
    assert_eq!(status(&rows[0]), "Done");
    assert_eq!(status(&rows[2]), "");

    let bulk_delete = format!("{rows_path}/bulk-delete");
    let deleted = alice.post(&bulk_delete, json!({"ids": selected})).await;
    assert_eq!(deleted.status, 200);
    assert_eq!(deleted.json(), json!({"deleted": 2}));
    assert_eq!(pluck(&alice.read(&view).await["rows"], "title"), ["C"]);
}
