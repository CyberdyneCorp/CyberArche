//! Against the real CyberdyneAuth and PostgreSQL. Skipped without
//! `TEST_DATABASE_URL` and the `CYBERARCHE_IT_*` variables, which name the auth
//! service (`AUTH_URL`) and a test user (`EMAIL`, `PASSWORD`).

use crate::empty_database::EmptyDatabase;
use crate::support::{Client, Service, Socket, blocks_after, edit, id, ids, paragraph};
use cyberarche_postgres::migrate;
use cyberarche_server::Overrides;
use reqwest::Method;
use serde_json::json;

/// A variable whose absence skips the test.
pub fn live(name: &str) -> Option<String> {
    let value = std::env::var(format!("CYBERARCHE_IT_{name}")).ok();
    if value.is_none() {
        eprintln!("skipped: CYBERARCHE_IT_{name} is not set");
    }
    value
}

/// The URL of the auth service and a token for the test user.
pub async fn sign_in() -> Option<(String, String)> {
    let url = live("AUTH_URL")?;
    let login = json!({"email": live("EMAIL")?, "password": live("PASSWORD")?});
    let client = Client::new(url.trim_end_matches('/'));
    let reply = client.post("/auth/login", login).await;
    assert_eq!(reply.status, 200);
    let token = reply.json()["access_token"].as_str().unwrap().to_owned();
    Some((url, token))
}

async fn start() -> Option<(Service, String, EmptyDatabase)> {
    let (auth, token) = sign_in().await?;
    let database = EmptyDatabase::create().await?;
    migrate(&database.url).await.unwrap();
    let changes = [
        ("backend", "postgres"),
        ("database_url", database.url.as_str()),
        (
            "connector_secret_key",
            "live-test-key-of-at-least-32-characters",
        ),
        ("auth_base_url", auth.as_str()),
    ];
    let service = Service::with(&changes, Overrides::default()).await;
    Some((service, token, database))
}

#[tokio::test]
async fn live_jwt_verifies_against_real_jwks() {
    let Some((service, token, _database)) = start().await else {
        return;
    };
    let claims = service.container.tokens.verify(&token).await.unwrap();
    assert!(!claims.subject.is_empty());
    assert!(!claims.tenant_id.is_empty());
}

#[tokio::test]
async fn live_tampered_token_is_rejected() {
    let Some((service, token, _database)) = start().await else {
        return;
    };
    let forged = format!("{}AAAA", &token[..token.len() - 4]);
    let refused = service.anonymous().bearer(&forged).get("/workspaces").await;
    assert_eq!(refused.status, 401);
}

#[tokio::test]
async fn live_vertical_flow_on_postgres_with_real_auth() {
    let Some((service, token, _database)) = start().await else {
        return;
    };
    let garbage = service.anonymous().bearer("x.y.z");
    assert_eq!(garbage.get("/workspaces").await.status, 401);

    let user = service.anonymous().bearer(&token);
    let workspace = user.workspace("IT").await;
    let document = user.document(&workspace, "Doc").await;
    let child = json!({
        "workspace_id": id(&workspace),
        "title": "Child",
        "parent_id": id(&document),
    });
    let child = user.create("/documents", child).await;
    let (workspace, parent) = (id(&workspace), id(&document));
    let children = format!("/documents?workspace_id={workspace}&parent_id={parent}");
    assert_eq!(ids(&user.read(&children).await), [id(&child)]);

    let snapshots = format!("/documents/{parent}/snapshots");
    let content = json!({"content": {"blocks": [paragraph("b1", "x")]}});
    let snapshot = user.create(&snapshots, content).await;
    let restore = format!("{snapshots}/{}/restore", id(&snapshot));
    let restored = user.act(&restore).await;
    assert_eq!(restored.json()["restored_from"], snapshot["id"]);

    let child = format!("/documents/{}", id(&child));
    let trashed = user.send(Method::DELETE, &child, None).await;
    assert_eq!(trashed.json()["trashed"], true);
    let restored = user.act(&format!("{child}/restore")).await;
    assert_eq!(restored.json()["trashed"], false);
}

#[tokio::test]
async fn live_realtime_sync_over_postgres() {
    let Some((service, token, _database)) = start().await else {
        return;
    };
    let user = service.anonymous().bearer(&token);
    let document = user.document(&user.workspace("RT").await, "Live").await;
    let mut first = Socket::open(&service.url, id(&document), Some(&token)).await;
    let mut second = Socket::open(&service.url, id(&document), Some(&token)).await;
    first.update().await;
    second.update().await;
    first
        .send_update(&edit("b1", "postgres-backed live edit"))
        .await;
    let update = second.update().await;
    assert_eq!(blocks_after(&[&update])[0].1, "postgres-backed live edit");
}
