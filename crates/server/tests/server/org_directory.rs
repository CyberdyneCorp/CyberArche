use crate::support::{Service, with_tokens};
use crate::upstream::Server;
use cyberarche_application::memory::FixedClock;
use cyberarche_providers::{AuthConfig, CyberdyneDirectory, READ_TIMEOUT, StaticToken, client};
use cyberarche_server::Overrides;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn upstream_unavailable_maps_to_503() {
    let auth = Server::json(500, json!({})).await;
    let config = AuthConfig {
        base_url: auth.url.clone(),
        ..AuthConfig::default()
    };
    let token = Arc::new(StaticToken("service".to_owned()));
    let clock = Arc::new(FixedClock::default());
    let directory = CyberdyneDirectory::new(&config, client(READ_TIMEOUT).unwrap(), token, clock);
    let overrides = Overrides {
        directory: Some(Arc::new(directory.unwrap())),
        ..with_tokens()
    };
    let service = Service::with(&[], overrides).await;
    let reply = service.alice().get("/org/users").await;
    assert_eq!(reply.status, 503);
    assert_eq!(reply.json()["error"], "UpstreamUnavailable");
}
