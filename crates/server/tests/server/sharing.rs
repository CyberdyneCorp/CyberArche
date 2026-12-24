use crate::support::{Client, Mcp, Service, id, ids, pluck};
use serde_json::{Value, json};
use std::collections::HashSet;

async fn document(client: &Client) -> (Value, String) {
    let workspace = client.workspace("WS").await;
    let document = client.document(&workspace, "Doc").await;
    let path = format!("/documents/{}", id(&document));
    (document, path)
}

async fn open(service: &Service, link: &str) -> crate::support::Reply {
    let path = format!("/share-links/{link}/open");
    service.user("bob").act(&path).await
}

#[tokio::test]
async fn share_flow_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (document, path) = document(&alice).await;
    let links = format!("{path}/share-links");
    let link = alice.create(&links, json!({"permission": "view"})).await;

    let path = format!("/share-links/{}/open", id(&link));
    assert_eq!(service.user("mallory").act(&path).await.status, 403);
    let opened = open(&service, id(&link)).await;
    assert_eq!(opened.status, 200);
    assert_eq!(opened.json()["document_id"], document["id"]);

    let revoked = alice.delete(&format!("{links}/{}", id(&link))).await;
    assert_eq!(revoked.json()["revoked"], true);
    assert_eq!(open(&service, id(&link)).await.status, 403);
}

#[tokio::test]
async fn invite_and_document_grant_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (document, path) = document(&alice).await;
    let workspace = document["workspace_id"].as_str().unwrap();
    let invite = json!({"user_id": "bob", "role": "editor"});
    let invited = alice
        .create(&format!("/workspaces/{workspace}/invites"), invite)
        .await;
    assert_eq!(invited["user_id"], "bob");
    assert_eq!(invited["role"], "editor");
    assert!(invited["granted_at"].is_string());

    let grant = json!({"user_id": "carol", "role": "viewer"});
    let granted = alice.create(&format!("{path}/grants"), grant).await;
    assert_eq!(granted["user_id"], "carol");
    assert_eq!(granted["role"], "viewer");

    let outsider = json!({"user_id": "mallory", "role": "viewer"});
    let refused = alice.post(&format!("{path}/grants"), outsider).await;
    assert_eq!(refused.status, 422);

    let shared = service.user("carol").read("/shared").await;
    assert_eq!(ids(&shared), [id(&document)]);
    // Its owner does not need the grant.
    assert_eq!(alice.read("/shared").await, json!([]));
}

#[tokio::test]
async fn invite_and_grant_error_mapping_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let invites = format!("/workspaces/{}/invites", id(&workspace));

    let carol = json!({"user_id": "carol", "role": "viewer"});
    assert_eq!(
        service.user("mallory").post(&invites, carol).await.status,
        403
    );
    let grant = json!({"user_id": "bob", "role": "viewer"});
    let missing = alice.post("/documents/no-such-doc/grants", grant).await;
    assert_eq!(missing.status, 404);
    let unknown_role = json!({"user_id": "bob", "role": "sudo"});
    assert_eq!(alice.post(&invites, unknown_role).await.status, 422);
}

#[tokio::test]
async fn share_link_listing_and_errors_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (document, path) = document(&alice).await;
    let links = format!("{path}/share-links");
    alice.create(&links, json!({"permission": "view"})).await;
    let expiring = json!({"permission": "edit", "expires_at": "2999-01-01T00:00:00Z"});
    let expiring = alice.create(&links, expiring).await;
    assert_eq!(expiring["expires_at"], "2999-01-01T00:00:00Z");

    let listed = alice.read(&links).await;
    let permissions: HashSet<_> = pluck(&listed, "permission").into_iter().collect();
    assert_eq!(permissions, HashSet::from(["view", "edit"]));
    assert_eq!(pluck(&listed, "document_id"), [id(&document); 2]);
    let mut items = listed.as_array().unwrap().iter();
    assert!(items.all(|link| link["revoked"] == false));

    // The answer does not tell that the document exists.
    assert_eq!(service.user("mallory").get(&links).await.status, 404);
    let unknown = alice.delete(&format!("{links}/no-such-link")).await;
    assert_eq!(unknown.status, 404);
    assert_eq!(open(&service, "no-such-link").await.status, 403);
}

#[tokio::test]
async fn comment_flow_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, path) = document(&alice).await;
    let comments = format!("{path}/comments");
    let new = json!({"block_id": "b1", "body": "typo here"});
    let comment = alice.create(&comments, new).await;
    assert_eq!(comment["block_id"], "b1");
    assert_eq!(comment["author_id"], "alice");
    assert_eq!(comment["body"], "typo here");
    assert_eq!(comment["resolved"], false);
    assert_eq!(ids(&alice.read(&comments).await), [id(&comment)]);

    let resolved = alice
        .act(&format!("{comments}/{}/resolve", id(&comment)))
        .await;
    assert_eq!(resolved.status, 200);
    assert_eq!(resolved.json()["resolved"], true);
    let missing = alice
        .act(&format!("{comments}/no-such-comment/resolve"))
        .await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
async fn view_link_visitor_can_read_but_not_comment_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (document, path) = document(&alice).await;
    let link = json!({"permission": "view"});
    let link = alice.create(&format!("{path}/share-links"), link).await;
    let opened = open(&service, id(&link)).await;
    let expected = json!({"document_id": id(&document), "title": "Doc"});
    assert_eq!(opened.json(), expected);

    let bob = service.user("bob");
    let comments = format!("{path}/comments");
    assert_eq!(bob.read(&comments).await, json!([]));
    let comment = json!({"block_id": "b1", "body": "hi"});
    assert_eq!(bob.post(&comments, comment).await.status, 403);
}

/// Regression: there was no way to see or take back a grant.
#[tokio::test]
async fn grants_are_listed_and_removed_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, path) = document(&alice).await;
    let grants = format!("{path}/grants");
    assert_eq!(alice.read(&grants).await, json!([]));
    let bob = json!({"user_id": "bob", "role": "viewer"});
    let bob = alice.create(&grants, bob).await;
    let carol = json!({"user_id": "carol", "role": "commenter"});
    let carol = alice.create(&grants, carol).await;
    assert_eq!(alice.read(&grants).await, json!([bob, carol]));

    // Granting again changes the role.
    let editor = json!({"user_id": "carol", "role": "editor"});
    alice.create(&grants, editor).await;
    let listed = alice.read(&grants).await;
    assert_eq!(pluck(&listed, "role"), ["viewer", "editor"]);

    let comments = format!("{path}/comments");
    let visitor = service.user("carol");
    assert_eq!(visitor.get(&comments).await.status, 200);
    let remove = format!("{grants}/carol");
    let removed = alice.delete(&remove).await;
    assert_eq!((removed.status, removed.body.len()), (204, 0));
    assert_eq!(visitor.get(&comments).await.status, 403);
    assert_eq!(pluck(&alice.read(&grants).await, "user_id"), ["bob"]);
    assert_eq!(alice.delete(&remove).await.status, 404);
}

#[tokio::test]
async fn the_annotator_role_is_accepted_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, path) = document(&alice).await;
    let grants = format!("{path}/grants");
    let bob = json!({"user_id": "bob", "role": "annotator"});
    alice.create(&grants, bob).await;
    assert_eq!(pluck(&alice.read(&grants).await, "role"), ["annotator"]);
    let comment = json!({"block_id": "b1", "body": "hi"});
    let comments = format!("{path}/comments");
    service.user("bob").create(&comments, comment).await;
}

#[tokio::test]
async fn only_owners_see_and_remove_grants_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, path) = document(&alice).await;
    let grants = format!("{path}/grants");
    let editor = json!({"user_id": "bob", "role": "editor"});
    alice.create(&grants, editor).await;
    for (user, status) in [("bob", 403), ("carol", 403), ("mallory", 404)] {
        let user = service.user(user);
        assert_eq!(user.get(&grants).await.status, status);
        let removed = user.delete(&format!("{grants}/bob")).await;
        assert_eq!(removed.status, status);
    }
    assert_eq!(alice.read(&grants).await.as_array().unwrap().len(), 1);
    let missing = "/documents/no-such-doc/grants";
    assert_eq!(alice.get(missing).await.status, 404);
}

/// Regression: access outlived the link, on every surface.
#[tokio::test]
async fn revoking_a_link_ends_access_over_http_and_mcp() {
    let service = Service::start().await;
    let alice = service.alice();
    let (document, path) = document(&alice).await;
    let links = format!("{path}/share-links");
    let link = alice.create(&links, json!({"permission": "view"})).await;
    let bob = service.user("bob");
    let mcp = Mcp::new(&service.mcp().await).as_user("bob");
    let read = async || {
        let arguments = json!({"document_id": id(&document)});
        let over_mcp = mcp.call("read_document", arguments).await;
        (bob.get(&path).await.status, over_mcp.is_ok())
    };
    assert_eq!(read().await, (403, false));
    let opened = bob.act(&format!("/share-links/{}/open", id(&link))).await;
    assert_eq!(opened.status, 200);
    assert_eq!(read().await, (200, true));
    assert_eq!(ids(&bob.read("/shared").await), [id(&document)]);
    // What a link gives is not a grant.
    assert_eq!(alice.read(&format!("{path}/grants")).await, json!([]));

    alice.delete(&format!("{links}/{}", id(&link))).await;
    assert_eq!(read().await, (403, false));
    assert_eq!(bob.read("/shared").await, json!([]));
}

/// Regression: a creator who opened their own link lost the document.
#[tokio::test]
async fn an_owner_may_open_their_own_link_over_http() {
    let service = Service::start().await;
    let alice = service.alice();
    let (_, path) = document(&alice).await;
    let links = format!("{path}/share-links");
    let link = alice.create(&links, json!({"permission": "view"})).await;
    alice.act(&format!("/share-links/{}/open", id(&link))).await;
    assert_eq!(alice.get(&links).await.status, 200);
}
