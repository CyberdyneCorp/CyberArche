use crate::support::{Service, id, pluck};
use serde_json::json;

#[tokio::test]
async fn members_endpoints_roundtrip() {
    let service = Service::start().await;
    let alice = service.alice();
    let base = format!("/workspaces/{}", id(&alice.workspace("Eng").await));
    let invite = json!({"user_id": "bob", "role": "editor"});
    alice.create(&format!("{base}/invites"), invite).await;

    let members = alice.read(&format!("{base}/members")).await;
    assert_eq!(pluck(&members, "user_id"), ["alice", "bob"]);
    assert_eq!(pluck(&members, "role"), ["owner", "editor"]);

    let bob = format!("{base}/members/bob");
    let patched = alice.patch(&bob, json!({"role": "viewer"})).await;
    assert_eq!(patched.status, 200);
    assert_eq!(patched.json()["role"], "viewer");
    assert_eq!(alice.delete(&bob).await.status, 204);

    let last_owner = format!("{base}/members/alice");
    let demoted = alice.patch(&last_owner, json!({"role": "editor"})).await;
    assert_eq!(demoted.status, 409);
}

#[tokio::test]
async fn members_listing_requires_membership() {
    let service = Service::start().await;
    let workspace = service.alice().workspace("Eng").await;
    let path = format!("/workspaces/{}/members", id(&workspace));
    assert_eq!(service.user("mallory").get(&path).await.status, 403);
}

#[tokio::test]
async fn org_users_endpoint() {
    let service = Service::start().await;
    let page = service.alice().read("/org/users?search=bob").await;
    assert_eq!(page["users"][0]["id"], "bob");
    assert_eq!(page["total"], 1);
}
