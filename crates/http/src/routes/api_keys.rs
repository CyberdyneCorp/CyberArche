//! Keys with which programs act as the user (api-keys spec).

use crate::ApiState;
use crate::dto::{OptionalTime, Time};
use crate::extract::{Body, Created, Reply, Session, created, list, reply};
use crate::lax;
use axum::Router;
use axum::extract::Path;
use axum::routing::{delete, get};
use chrono::{DateTime, Utc};
use cyberarche_domain::api_keys::ApiKey;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/api-keys", get(list_keys).post(create))
        .route("/api/v1/api-keys/{key_id}", delete(revoke))
}

#[derive(Serialize)]
struct ApiKeyResponse {
    id: String,
    name: String,
    prefix: String,
    created_at: Time,
    expires_at: OptionalTime,
    revoked: bool,
    last_used_at: OptionalTime,
}

impl From<ApiKey> for ApiKeyResponse {
    fn from(key: ApiKey) -> Self {
        Self {
            id: key.id,
            name: key.name,
            prefix: key.prefix,
            created_at: key.created_at.into(),
            expires_at: key.expires_at.into(),
            revoked: key.revoked_at.is_some(),
            last_used_at: key.last_used_at.into(),
        }
    }
}

#[derive(Deserialize)]
struct CreateRequest {
    #[serde(deserialize_with = "lax::text::<_, 120>")]
    name: String,
    #[serde(default, deserialize_with = "lax::optional_time")]
    expires_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct CreatedKeyResponse {
    #[serde(flatten)]
    key: ApiKeyResponse,
    /// Shown only this once.
    secret: String,
}

async fn create(session: Session, Body(body): Body<CreateRequest>) -> Created<CreatedKeyResponse> {
    let keys = &session.cases.api_keys;
    let new = keys.create(&session.caller, &body.name, body.expires_at);
    let new = new.await?;
    created(CreatedKeyResponse {
        key: new.key.into(),
        secret: new.secret,
    })
}

async fn list_keys(session: Session) -> Reply<Vec<ApiKeyResponse>> {
    list(session.cases.api_keys.list(&session.caller).await?)
}

async fn revoke(session: Session, Path(id): Path<String>) -> Reply<ApiKeyResponse> {
    reply(session.cases.api_keys.revoke(&session.caller, &id).await?)
}
