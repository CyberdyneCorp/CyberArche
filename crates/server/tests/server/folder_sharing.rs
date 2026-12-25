//! Shared folders on every surface: HTTP, live connections, MCP and files
//! (permissions-sharing spec).

use crate::support::{Client, Mcp, Reply, Service, V1, blocks_after, edit, id, ids, paragraph};
use cyberarche_domain::memberships::Role;
use serde_json::{Value, json};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage";

/// Alice's private folder "Outer" with "Inner" in it, and a document in that one.
/// Bob has no role in the workspace.
struct Shared {
    service: Service,
    outer: Value,
    inner: Value,
    document: Value,
}

impl Shared {
    async fn new() -> Self {
        let service = Service::start().await;
        let alice = service.alice();
        let workspace = alice.workspace("WS").await;
        let folders = format!("/workspaces/{}/folders", id(&workspace));
        let outer = alice.create(&folders, json!({"name": "Outer"})).await;
        let inner = json!({"name": "Inner", "parent_folder_id": id(&outer)});
        let inner = alice.create(&folders, inner).await;
        let document = create(&alice, &inner, "Plan").await.expect(201);
        alice
            .write(&document, json!([paragraph("b1", "hello")]))
            .await;
        Self {
            service,
            outer,
            inner,
            document,
        }
    }

    async fn with(role: &str) -> Self {
        let shared = Self::new().await;
        shared.share("bob", role).await.expect(201);
        shared
    }

    async fn share(&self, user: &str, role: &str) -> Reply {
        let body = json!({"user_id": user, "role": role});
        self.service.alice().post(&self.grants(), body).await
    }

    async fn unshare(&self, user: &str) -> u16 {
        let path = format!("{}/{user}", self.grants());
        self.service.alice().delete(&path).await.status
    }

    fn grants(&self) -> String {
        format!("/folders/{}/grants", id(&self.outer))
    }

    fn path(&self) -> String {
        format!("/documents/{}", id(&self.document))
    }

    fn bob(&self) -> Client {
        self.service.user("bob")
    }
}

async fn create(client: &Client, folder: &Value, title: &str) -> Reply {
    let workspace = folder["workspace_id"].clone();
    let body = json!({"workspace_id": workspace, "title": title, "folder_id": id(folder)});
    client.post("/documents", body).await
}

#[tokio::test]
async fn a_share_opens_nested_items_until_it_is_removed() {
    let shared = Shared::with("viewer").await;
    let bob = shared.bob();
    assert_eq!(bob.read(&shared.path()).await["role"], "viewer");
    let outer = format!("/folders/{}", id(&shared.outer));
    let folder = bob.read(&outer).await;
    assert_eq!(folder["role"], "viewer");
    assert_eq!(folder["owner_id"], "alice");
    let children = bob.read(&format!("{outer}/folders")).await;
    assert_eq!(ids(&children), [id(&shared.inner)]);
    let listed = bob.read("/shared/folders").await;
    assert_eq!(ids(&listed), [id(&shared.outer)]);
    assert_eq!(listed[0]["role"], "viewer");
    assert_eq!(bob.read("/shared").await, json!([]));

    // Shared again with another role, which replaces the first.
    shared.share("bob", "commenter").await.expect(201);
    assert_eq!(bob.read(&shared.path()).await["role"], "commenter");
    let grants = shared.service.alice().read(&shared.grants()).await;
    assert_eq!(grants.as_array().unwrap().len(), 1);
    assert_eq!(grants[0]["user_id"], "bob");
    assert_eq!(grants[0]["granted_by"], "alice");
    assert!(grants[0]["granted_at"].is_string());

    assert_eq!(shared.unshare("bob").await, 204);
    assert_eq!(shared.unshare("bob").await, 404);
    assert_eq!(bob.get(&shared.path()).await.status, 403);
    assert_eq!(bob.get(&outer).await.status, 404);
    assert_eq!(bob.read("/shared/folders").await, json!([]));
}

#[tokio::test]
async fn each_level_over_http() {
    let shared = Shared::new().await;
    let bob = shared.bob();
    let anchor = json!({"block_id": "b1", "start": 0, "end": 5, "quote": "hello",
        "prefix": "", "suffix": ""});
    let actions = [
        ("comments", json!({"block_id": "b1", "body": "x"})),
        ("annotations", json!({"anchor": anchor, "colour": "yellow"})),
        ("snapshots", json!({"content": {"blocks": []}})),
        ("share-links", json!({"permission": "view"})),
    ];
    let levels = ["viewer", "commenter", "annotator", "editor", "owner"];
    for (level, role) in levels.into_iter().enumerate() {
        shared.share("bob", role).await.expect(201);
        assert_eq!(bob.read(&shared.path()).await["role"], role);
        for (needed, (action, body)) in actions.iter().enumerate() {
            let path = format!("{}/{action}", shared.path());
            let expected = if level > needed { 201 } else { 403 };
            let reply = bob.post(&path, body.clone()).await;
            assert_eq!(reply.status, expected, "{role} {action}");
        }
        let created = create(&bob, &shared.inner, "New").await;
        let expected = if level >= 3 { 201 } else { 403 };
        assert_eq!(created.status, expected, "{role}");
        let grants = bob.get(&shared.grants()).await;
        let expected = if level == 4 { 200 } else { 403 };
        assert_eq!(grants.status, expected, "{role}");
    }
}

#[tokio::test]
async fn folders_are_not_shared_outside_the_organization() {
    let shared = Shared::new().await;
    assert_eq!(shared.share("mallory", "viewer").await.status, 422);
    let mallory = shared.service.user("mallory");
    let outer = format!("/folders/{}", id(&shared.outer));
    for path in ["", "/folders", "/grants", "/access"] {
        let reply = mallory.get(&format!("{outer}{path}")).await;
        assert_eq!(reply.status, 404, "{path}");
    }
}

#[tokio::test]
async fn owners_read_who_has_access() {
    let shared = Shared::with("editor").await;
    let path = format!("{}/access", shared.path());
    let expected = json!([
        {"user_id": "alice", "role": "owner", "sources": [{
            "kind": "private_owner", "id": id(&shared.document),
            "name": "Plan", "role": "owner",
        }]},
        {"user_id": "bob", "role": "editor", "sources": [{
            "kind": "folder", "id": id(&shared.outer), "name": "Outer", "role": "editor",
        }]},
    ]);
    assert_eq!(shared.service.alice().read(&path).await, expected);
    assert_eq!(shared.bob().get(&path).await.status, 403);
    let path = format!("/folders/{}/access", id(&shared.inner));
    let people = shared.service.alice().read(&path).await;
    assert_eq!(people.as_array().unwrap().len(), 2);
    assert_eq!(shared.bob().get(&path).await.status, 403);
}

#[tokio::test]
async fn a_live_connection_ends_with_the_folder_share() {
    let shared = Shared::with("editor").await;
    let service = &shared.service;
    let url = crate::ws_relay::attentive(service, service.container.cases.clone()).await;
    let mut alice = crate::ws_relay::connect(&url, &shared.document, "alice").await;
    let mut bob = crate::ws_relay::connect(&url, &shared.document, "bob").await;
    bob.send_update(&edit("b2", "from bob")).await;
    let update = alice.update().await;
    bob.update().await;
    assert_eq!(blocks_after(&[&update])[0].1, "from bob");
    shared.unshare("bob").await;
    assert_eq!(bob.close_code().await, 4403);
}

#[tokio::test]
async fn mcp_tools_follow_the_folder_share() {
    let shared = Shared::with("viewer").await;
    let mcp = Mcp::new(&shared.service.mcp().await).as_user("bob");
    let document = id(&shared.document);
    let read = async || {
        mcp.call("read_document", json!({"document_id": document}))
            .await
    };
    let insert = async || {
        let blocks = json!([paragraph("b2", "via MCP")]);
        let arguments = json!({"document_id": document, "blocks": blocks});
        mcp.call("insert_blocks", arguments).await
    };
    let search = async || {
        let found = mcp.call("search_documents", json!({"query": "plan"}));
        ids(&found.await.unwrap()["result"]).len()
    };
    assert!(read().await.is_ok());
    assert_eq!(search().await, 1);
    assert!(insert().await.is_err());
    shared.share("bob", "editor").await.expect(201);
    insert().await.unwrap();
    shared.unshare("bob").await;
    assert!(read().await.is_err());
    assert!(insert().await.is_err());
    assert_eq!(search().await, 0);
}

#[tokio::test]
async fn images_are_served_through_the_document() {
    let shared = Shared::with("editor").await;
    let bob = shared.bob();
    let files = format!("{}/files", shared.path());
    let uploaded = bob.upload(&files, "a.png", PNG, "image/png").await;
    let uploaded = uploaded.expect(201);
    let url = uploaded["url"].as_str().unwrap();
    let one = format!("{files}/{}", id(&uploaded));
    assert_eq!(bob.get(&one).await.status, 404);
    let image = json!({"id": "i", "type": "image", "data": {"url": url}});
    shared
        .service
        .alice()
        .write(&shared.document, json!([image]))
        .await;
    let served = bob.get(&one).await;
    assert_eq!(served.status, 200);
    assert_eq!(served.body, PNG);
    assert!(served.header("content-type").starts_with("image/png"));
    // The address in the workspace still needs a role there.
    let direct = url.strip_prefix(V1).unwrap();
    assert_eq!(bob.get(direct).await.status, 403);

    shared.share("bob", "viewer").await.expect(201);
    let refused = bob.upload(&files, "a.png", PNG, "image/png").await;
    assert_eq!(refused.status, 403);
    shared.unshare("bob").await;
    assert_eq!(bob.get(&one).await.status, 403);
    let mallory = shared.service.user("mallory");
    assert_eq!(mallory.get(&one).await.status, 404);
}

/// A workspace role gives nothing on a private folder, and the share adds to it.
#[tokio::test]
async fn a_member_of_the_workspace_finds_the_shared_folder_in_its_list() {
    let shared = Shared::new().await;
    let workspace = json!({"id": shared.outer["workspace_id"]});
    shared.service.grant(&workspace, "bob", Role::Viewer).await;
    let folders = format!("/workspaces/{}/folders", id(&workspace));
    assert_eq!(shared.bob().read(&folders).await, json!([]));
    shared.share("bob", "viewer").await.expect(201);
    let listed = shared.bob().read(&folders).await;
    assert_eq!(listed.as_array().unwrap().len(), 2);
}
