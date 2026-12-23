//! What applies to every request: the access log, CORS, security headers and the
//! login rate limit (security audit F-005 and F-006).

use crate::ApiState;
use crate::error::ApiError;
use axum::Json;
use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{
    CONTENT_SECURITY_POLICY, HeaderName, REFERRER_POLICY, RETRY_AFTER, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Redirect, Response};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};

const PREFLIGHT_AGE: Duration = Duration::from_secs(600);

const SECURITY_HEADERS: [(HeaderName, &str); 5] = [
    (X_FRAME_OPTIONS, "DENY"),
    (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (
        CONTENT_SECURITY_POLICY,
        "default-src 'none'; frame-ancestors 'none'",
    ),
    (
        STRICT_TRANSPORT_SECURITY,
        "max-age=31536000; includeSubDomains",
    ),
];

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidCorsOrigins(String);

impl fmt::Display for InvalidCorsOrigins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CYBERARCHE_CORS_ORIGINS must not contain {:?}", self.0)
    }
}

impl std::error::Error for InvalidCorsOrigins {}

/// Refuses `*`: together with credentials it would let any site read what a
/// signed-in user may read.
pub fn validate_origins(origins: &[String]) -> Result<Vec<HeaderValue>, InvalidCorsOrigins> {
    let parse = |origin: &String| {
        let value = HeaderValue::from_str(origin).ok();
        value
            .filter(|_| origin != "*")
            .ok_or_else(|| InvalidCorsOrigins(origin.clone()))
    };
    origins.iter().map(parse).collect()
}

/// The layer added last sees a request first. CORS surrounds the rate limit, or
/// browsers would report a CORS failure in place of the 429.
pub fn wrap(routes: Router<ApiState>, origins: Vec<HeaderValue>) -> Router<ApiState> {
    let limiter = Arc::new(RateLimiter::default());
    routes
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(CatchPanicLayer::new())
        .layer(from_fn_with_state(limiter, limit_logins))
        .layer(from_fn(add_security_headers))
        .layer(cors(origins))
        .layer(from_fn(log_access))
}

fn cors(origins: Vec<HeaderValue>) -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_credentials(true)
        .allow_methods([
            Method::DELETE,
            Method::GET,
            Method::HEAD,
            Method::OPTIONS,
            Method::PATCH,
            Method::POST,
            Method::PUT,
        ])
        .allow_headers(AllowHeaders::mirror_request())
        .max_age(PREFLIGHT_AGE)
}

async fn not_found(uri: Uri) -> Response {
    let path = uri.path().trim_end_matches('/');
    // Collapsing leading slashes keeps the redirect on this host.
    if path.len() < uri.path().len() && !path.is_empty() && !path.starts_with("//") {
        let query = uri.query().map(|query| format!("?{query}"));
        return Redirect::temporary(&format!("{path}{}", query.unwrap_or_default()))
            .into_response();
    }
    ApiError::Status(StatusCode::NOT_FOUND, "Not Found").into_response()
}

async fn method_not_allowed() -> ApiError {
    ApiError::Status(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed")
}

async fn log_access(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    // Without the query, which may hold what the user searched for.
    let path = request.uri().path().to_owned();
    let response = next.run(request).await;
    let status = response.status().as_u16();
    let elapsed_ms = started.elapsed().as_secs_f64() * 1e3;
    tracing::info!("{method} {path} -> {status} ({elapsed_ms:.1}ms)");
    response
}

async fn add_security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    for (name, value) in SECURITY_HEADERS {
        let headers = response.headers_mut();
        headers
            .entry(name)
            .or_insert(HeaderValue::from_static(value));
    }
    response
}

/// Only signing in is limited. The web app refreshes its session on every load,
/// so a limit there would lock out normal users.
const LOGIN_PATH: &str = "/api/v1/auth/session";
const MAX_LOGINS: usize = 10;
const WINDOW: Duration = Duration::from_secs(60);
/// Clients beyond this number make the limiter drop those it need not remember.
const SWEEP_SIZE: usize = 1024;

/// Limits every client on its own. Each replica counts for itself, so this slows
/// guessing from one source but does not replace a limit at the gateway.
#[derive(Default)]
struct RateLimiter(Mutex<HashMap<String, VecDeque<Instant>>>);

impl RateLimiter {
    /// Counts an attempt, or tells how long to wait for the next.
    fn attempt(&self, client: String, now: Instant) -> Result<(), Duration> {
        let recent = |at: &Instant| now.duration_since(*at) <= WINDOW;
        let mut clients = self.0.lock();
        if clients.len() >= SWEEP_SIZE {
            clients.retain(|_, attempts| attempts.back().is_some_and(recent));
        }
        let attempts = clients.entry(client).or_default();
        while attempts.front().is_some_and(|at| !recent(at)) {
            attempts.pop_front();
        }
        match attempts.front() {
            Some(first) if attempts.len() >= MAX_LOGINS => {
                Err(WINDOW.saturating_sub(now.duration_since(*first)))
            }
            _ => {
                attempts.push_back(now);
                Ok(())
            }
        }
    }
}

/// The first forwarded address: behind the proxy every connection comes from the
/// proxy, and all users would share one limit.
fn client_of(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let forwarded = headers.get("x-forwarded-for");
    let forwarded = forwarded.and_then(|value| value.to_str().ok()?.split(',').next());
    match forwarded.map(str::trim).filter(|client| !client.is_empty()) {
        Some(client) => client.to_owned(),
        None => peer.map_or_else(|| "unknown".to_owned(), |peer| peer.ip().to_string()),
    }
}

async fn limit_logins(
    State(limiter): State<Arc<RateLimiter>>,
    request: Request,
    next: Next,
) -> Response {
    if request.uri().path().trim_end_matches('/') != LOGIN_PATH {
        return next.run(request).await;
    }
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    let client = client_of(request.headers(), peer.map(|peer| peer.0));
    match limiter.attempt(client, Instant::now()) {
        Ok(()) => next.run(request).await,
        Err(wait) => {
            let retry_after = [(RETRY_AFTER, (wait.as_secs() + 1).to_string())];
            let body = json!({"error": "RateLimited", "detail": "too many attempts"});
            (StatusCode::TOO_MANY_REQUESTS, retry_after, Json(body)).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_are_allowed_again_after_the_window() {
        let limiter = RateLimiter::default();
        let start = Instant::now();
        for _ in 0..MAX_LOGINS {
            assert_eq!(limiter.attempt("a".to_owned(), start), Ok(()));
        }
        let soon = start + Duration::from_secs(20);
        let wait = limiter.attempt("a".to_owned(), soon);
        assert_eq!(wait, Err(Duration::from_secs(40)));
        let later = start + WINDOW + Duration::from_secs(1);
        assert_eq!(limiter.attempt("a".to_owned(), later), Ok(()));
    }

    #[test]
    fn clients_that_went_away_are_forgotten() {
        let limiter = RateLimiter::default();
        let start = Instant::now();
        for client in 0..SWEEP_SIZE {
            limiter.attempt(client.to_string(), start).unwrap();
        }
        let later = start + WINDOW + Duration::from_secs(1);
        limiter.attempt("new".to_owned(), later).unwrap();
        assert_eq!(limiter.0.lock().len(), 1);
    }
}
