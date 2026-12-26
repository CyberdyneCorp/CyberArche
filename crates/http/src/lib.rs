//! The REST API and the realtime relay. Handlers only translate: they read the
//! request, call a use case and write its result.

mod decode;
mod dto;
mod error;
mod extract;
mod lax;
mod middleware;
mod realtime;
mod routes;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use cyberarche_application::UseCases;
use cyberarche_application::authz::AccessNews;
use cyberarche_application::ports::identity::{AuthGateway, TokenVerifier};
use std::sync::Arc;
use std::time::Duration;

pub use cyberarche_application::use_cases::realtime::FRAME_CONTROL;
pub use middleware::{InvalidCorsOrigins, validate_origins};
pub use realtime::{DocumentPeers, FRAME_AWARENESS, FRAME_UPDATE, PING_INTERVAL, Peer};

type Cases = Arc<UseCases>;

#[derive(Clone)]
pub struct ApiState {
    pub cases: Cases,
    pub tokens: Arc<dyn TokenVerifier>,
    /// `None` when the deployment has no login of its own.
    pub auth_gateway: Option<Arc<dyn AuthGateway>>,
    pub peers: Arc<DocumentPeers>,
    pub settings: Arc<HttpSettings>,
    /// Tells when open connections have to be checked at once. `None` when access is
    /// decided without the relationship graph.
    pub access_news: Option<Arc<AccessNews>>,
    /// `PING_INTERVAL`, except in tests.
    pub ping_interval: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct HttpSettings {
    pub cors_origins: Vec<String>,
    /// Authenticates the callbacks of the RAG service. Empty refuses them all.
    pub rag_webhook_secret: String,
    /// Empty when browser push is not configured.
    pub push_public_key: String,
}

/// Fails for CORS origins that would let any site read private answers.
pub fn router(state: ApiState) -> Result<Router, InvalidCorsOrigins> {
    let origins = validate_origins(&state.settings.cors_origins)?;
    let routes = routes::all()
        .merge(realtime::routes())
        // Uploads are limited by the use cases, which know what is allowed.
        .layer(DefaultBodyLimit::disable());
    Ok(middleware::wrap(routes, origins).with_state(state))
}
