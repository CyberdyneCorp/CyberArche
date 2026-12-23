//! Signing in to the web app (auth-integration spec).
//!
//! The refresh token never reaches scripts: it is in an HttpOnly cookie that is
//! only sent to these routes (security audit F-004).

use crate::ApiState;
use crate::error::{ApiError, Problem};
use crate::extract::Body;
use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::uri::Scheme;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use cyberarche_application::AppError;
use cyberarche_application::ports::identity::{AuthGateway, TokenPair};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

const COOKIE_NAME: &str = "cyberarche_refresh";
const COOKIE_PATH: &str = "/api/v1/auth/session";
const COOKIE_AGE_SECONDS: u32 = 30 * 24 * 3600;

pub fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/auth/session", post(create))
        .route("/api/v1/auth/session/refresh", post(refresh))
        .route("/api/v1/auth/session/logout", post(logout))
}

struct Gateway(Arc<dyn AuthGateway>);

impl FromRequestParts<ApiState> for Gateway {
    type Rejection = ApiError;

    async fn from_request_parts(_: &mut Parts, state: &ApiState) -> Result<Self, ApiError> {
        let gateway = state.auth_gateway.clone().map(Self);
        let missing = "session login is not configured on this deployment";
        gateway.ok_or_else(|| AppError::not_found(missing).into())
    }
}

#[derive(Deserialize)]
struct LoginRequest {
    email: String,
    password: String,
}

#[derive(Serialize)]
struct SessionResponse {
    access_token: String,
    token_type: &'static str,
}

async fn create(
    Gateway(gateway): Gateway,
    headers: HeaderMap,
    uri: Uri,
    Body(body): Body<LoginRequest>,
) -> Result<Response, ApiError> {
    if !is_email(&body.email) {
        return Err(ApiError::Invalid(Problem {
            kind: "value_error",
            location: vec![json!("body"), json!("email")],
            message: "value is not a valid email address".to_owned(),
        }));
    }
    let tokens = gateway.password_login(&body.email, &body.password).await?;
    signed_in(tokens, is_https(&headers, &uri))
}

/// Every refresh token is used once: the answer replaces the cookie.
async fn refresh(
    Gateway(gateway): Gateway,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response, ApiError> {
    let token = refresh_token(&headers);
    let token = token.ok_or_else(|| AppError::not_authenticated("no refresh session"))?;
    let tokens = gateway.refresh(token).await?;
    signed_in(tokens, is_https(&headers, &uri))
}

async fn logout() -> impl IntoResponse {
    let cookie = format!("{COOKIE_NAME}=\"\"; Max-Age=0; Path={COOKIE_PATH}; SameSite=lax");
    (StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)])
}

fn signed_in(tokens: TokenPair, https: bool) -> Result<Response, ApiError> {
    let secure = if https { "; Secure" } else { "" };
    let cookie = format!(
        "{COOKIE_NAME}={}; HttpOnly; Max-Age={COOKIE_AGE_SECONDS}; Path={COOKIE_PATH}; \
         SameSite=strict{secure}",
        tokens.refresh_token
    );
    let mut cookie = HeaderValue::from_str(&cookie).map_err(anyhow::Error::from)?;
    cookie.set_sensitive(true);
    let body = Json(SessionResponse {
        access_token: tokens.access_token,
        token_type: "bearer",
    });
    Ok(([(SET_COOKIE, cookie)], body).into_response())
}

fn refresh_token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get_all(COOKIE).iter();
    let mut cookies = cookies
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='));
    let (_, token) = cookies.find(|(name, _)| *name == COOKIE_NAME)?;
    let token = token.trim_matches('"');
    (!token.is_empty()).then_some(token)
}

/// TLS ends at the proxy, which tells the scheme the browser used.
fn is_https(headers: &HeaderMap, uri: &Uri) -> bool {
    let forwarded = headers.get("x-forwarded-proto");
    match forwarded.and_then(|scheme| scheme.to_str().ok()) {
        Some(scheme) => scheme.trim().eq_ignore_ascii_case("https"),
        None => uri.scheme() == Some(&Scheme::HTTPS),
    }
}

/// Catches typing errors. Whether the address exists is up to the auth service.
fn is_email(text: &str) -> bool {
    let Some((name, domain)) = text.rsplit_once('@') else {
        return false;
    };
    let is_label = |label: &str| {
        let valid = |c: char| c.is_alphanumeric() || c == '-';
        !label.is_empty()
            && label.chars().all(valid)
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    let valid = |c: char| !c.is_whitespace() && !c.is_control() && !"@()<>[]:;,\\\"".contains(c);
    let has_dots_inside = !name.starts_with('.') && !name.ends_with('.') && !name.contains("..");
    (1..=64).contains(&name.len())
        && name.chars().all(valid)
        && has_dots_inside
        && domain.contains('.')
        && domain.split('.').all(is_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_errors_in_addresses_are_found() {
        for good in ["u@t.io", "first.last+tag@sub.example.com", "ü@exämple.de"] {
            assert!(is_email(good), "{good}");
        }
        for bad in [
            "not-an-email",
            "@t.io",
            "u@",
            "u@t",
            "u@.io",
            "u@t..io",
            "a b@t.io",
            "a@b@t.io",
            ".a@t.io",
            "a..b@t.io",
            "u@-t.io",
            "",
        ] {
            assert!(!is_email(bad), "{bad}");
        }
    }

    #[test]
    fn the_cookie_is_found_among_others() {
        let headers = |value| HeaderMap::from_iter([(COOKIE, HeaderValue::from_static(value))]);
        let token = |value| refresh_token(&headers(value)).map(str::to_owned);
        assert_eq!(token("a=b; cyberarche_refresh=r=1").as_deref(), Some("r=1"));
        assert_eq!(token("cyberarche_refresh=\"\""), None);
        assert_eq!(token("a=b"), None);
    }

    #[test]
    fn the_proxy_tells_the_scheme() {
        let uri = Uri::from_static("/api/v1/auth/session");
        let headers = |value| {
            let name = "x-forwarded-proto".parse().unwrap();
            HeaderMap::from_iter([(name, HeaderValue::from_static(value))])
        };
        assert!(is_https(&headers("https"), &uri));
        assert!(!is_https(&headers("http"), &uri));
        assert!(!is_https(&HeaderMap::new(), &uri));
    }
}
