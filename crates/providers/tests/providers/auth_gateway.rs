//! Login and refresh through CyberdyneAuth.

use crate::support::{Server, http};
use cyberarche_application::AppError;
use cyberarche_application::ports::identity::AuthGateway;
use cyberarche_domain::DomainError;
use cyberarche_providers::{AuthConfig, CyberdyneGateway};
use serde_json::json;

fn gateway(server: &Server) -> CyberdyneGateway {
    let config = AuthConfig {
        base_url: server.url.clone(),
        ..AuthConfig::default()
    };
    CyberdyneGateway::new(&config, http()).unwrap()
}

fn is_refusal(error: &AppError) -> bool {
    matches!(error.domain(), Some(DomainError::NotAuthenticated(_)))
}

#[tokio::test]
async fn password_login_returns_token_pair() {
    let body = json!({"access_token": "a-token", "refresh_token": "r-token"});
    let server = Server::json(200, body).await;
    let pair = gateway(&server)
        .password_login("u@t.io", "pw")
        .await
        .unwrap();
    assert_eq!(
        (&*pair.access_token, &*pair.refresh_token),
        ("a-token", "r-token")
    );
    let request = server.request();
    assert_eq!(request.path, "/api/v1/auth/login");
    assert_eq!(request.json(), json!({"email": "u@t.io", "password": "pw"}));
}

#[tokio::test]
async fn bad_credentials_rejected() {
    let server = Server::json(401, json!({"detail": "nope"})).await;
    let refused = gateway(&server).password_login("u@t.io", "bad").await;
    assert!(is_refusal(&refused.err().unwrap()));
}

#[tokio::test]
async fn refresh_rotates_tokens() {
    let server = Server::json(200, json!({"access_token": "a2", "refresh_token": "r2"})).await;
    let pair = gateway(&server).refresh("r-token").await.unwrap();
    assert_eq!((&*pair.access_token, &*pair.refresh_token), ("a2", "r2"));
    let request = server.request();
    assert_eq!(request.path, "/api/v1/auth/refresh");
    assert_eq!(request.json(), json!({"refresh_token": "r-token"}));
}

#[tokio::test]
async fn an_answer_without_tokens_is_a_refusal() {
    let server = Server::json(200, json!({"access_token": "a", "refresh_token": ""})).await;
    let refused = gateway(&server).refresh("r-token").await;
    assert!(is_refusal(&refused.err().unwrap()));
}
