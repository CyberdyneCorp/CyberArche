use crate::support::Service;
use serde_json::json;

#[tokio::test]
async fn health_returns_ok() {
    let service = Service::start().await;
    assert_eq!(
        service.anonymous().read("/health").await,
        json!({"status": "ok"})
    );
}

/// Load balancers ask without a valid token.
#[tokio::test]
async fn health_requires_no_token() {
    let service = Service::start().await;
    let forged = service.anonymous().bearer("forged-token");
    assert_eq!(forged.read("/health").await, json!({"status": "ok"}));
}
