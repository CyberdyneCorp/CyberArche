use super::AuthConfig;
use super::claims::read_claims;
use crate::http::{Api, read_json, send, send_json};
use crate::json::{filled_text, objects};
use async_trait::async_trait;
use chrono::Utc;
use cyberarche_application::ports::identity::{Claims, ServiceTokens, TokenVerifier};
use cyberarche_application::{AppError, AppResult};
use indexmap::IndexMap;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use parking_lot::RwLock;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

const KEYS_LIFETIME: Duration = Duration::from_secs(300);
/// An unknown key id causes a refresh, but no more often than this. Otherwise
/// anyone could make the service flood the identity provider.
const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Default)]
struct SigningKeys {
    by_id: IndexMap<String, DecodingKey>,
    fetched_at: Option<Instant>,
}

impl SigningKeys {
    fn needs_refresh(&self, id: Option<&str>) -> bool {
        let Some(fetched_at) = self.fetched_at else {
            return true;
        };
        let age = fetched_at.elapsed();
        let unknown = id.is_some_and(|id| !self.by_id.contains_key(id));
        age > KEYS_LIFETIME || (unknown && age > MIN_REFRESH_INTERVAL)
    }

    /// The key with this id, or the first one for a token that names none.
    fn find(&self, id: Option<&str>) -> Option<DecodingKey> {
        let key = match id {
            Some(id) => self.by_id.get(id),
            None => self.by_id.values().next(),
        };
        key.cloned()
    }
}

/// Verifies JWTs with the provider's published keys, and asks the provider
/// about opaque tokens.
pub struct JwksTokenVerifier {
    api: Api,
    validation: Validation,
    tenant_claim: String,
    service_tokens: Option<Arc<dyn ServiceTokens>>,
    keys: RwLock<SigningKeys>,
}

impl JwksTokenVerifier {
    /// Without `service_tokens`, opaque tokens are refused.
    pub fn new(
        config: &AuthConfig,
        http: Client,
        service_tokens: Option<Arc<dyn ServiceTokens>>,
    ) -> AppResult<Self> {
        Ok(Self {
            api: config.api(http)?,
            validation: validation(config),
            tenant_claim: config.tenant_claim.clone(),
            service_tokens,
            keys: RwLock::default(),
        })
    }

    async fn verify_jwt(&self, token: &str) -> AppResult<Value> {
        let header = decode_header(token);
        let header = header.map_err(|error| refused("malformed token", &error))?;
        let key = self.signing_key(header.kid.as_deref()).await?;
        let key = key.ok_or_else(|| AppError::not_authenticated("no matching signing key"))?;
        let decoded = decode::<Value>(token, &key, &self.validation);
        let claims = decoded
            .map_err(|error| refused("invalid token", &error))?
            .claims;
        if issued_in_the_future(&claims) {
            let message = "invalid token: The token is not yet valid (iat)";
            return Err(AppError::not_authenticated(message));
        }
        Ok(claims)
    }

    async fn signing_key(&self, id: Option<&str>) -> AppResult<Option<DecodingKey>> {
        let needs_refresh = self.keys.read().needs_refresh(id);
        if needs_refresh {
            let by_id = self.fetch_keys().await?;
            *self.keys.write() = SigningKeys {
                by_id,
                fetched_at: Some(Instant::now()),
            };
        }
        Ok(self.keys.read().find(id))
    }

    async fn fetch_keys(&self) -> AppResult<IndexMap<String, DecodingKey>> {
        let url = self.api.url(".well-known/jwks.json", &[]);
        let keys = send_json(self.api.http.get(url)).await.map_err(|error| {
            tracing::warn!(%error, "cannot fetch the signing keys");
            AppError::not_authenticated("cannot reach the signing-key endpoint")
        })?;
        Ok(objects(&keys, "keys").filter_map(read_key).collect())
    }

    /// RFC 7662.
    async fn introspect(&self, token: &str) -> AppResult<Value> {
        let Some(service_tokens) = &self.service_tokens else {
            let message = "opaque tokens not supported without introspection";
            return Err(AppError::not_authenticated(message));
        };
        let service_token = service_tokens.service_token().await?;
        let request = self
            .api
            .http
            .post(self.api.url("api/v1/auth/introspect", &[]));
        let request = request.bearer_auth(service_token).form(&[("token", token)]);
        let response = send(request).await?;
        if response.status() != StatusCode::OK {
            return Err(AppError::not_authenticated("introspection failed"));
        }
        let claims = read_json(response).await?;
        if claims.get("active").and_then(Value::as_bool) != Some(true) {
            return Err(AppError::not_authenticated("token is not active"));
        }
        Ok(claims)
    }
}

#[async_trait]
impl TokenVerifier for JwksTokenVerifier {
    async fn verify(&self, token: &str) -> AppResult<Claims> {
        let is_jwt = token.matches('.').count() == 2;
        let claims = if is_jwt {
            self.verify_jwt(token).await?
        } else {
            self.introspect(token).await?
        };
        read_claims(&claims, &self.tenant_claim)
    }
}

/// Only RS256 is accepted. The expiry and, when configured, the issuer must be
/// there, not just be right if they are.
fn validation(config: &AuthConfig) -> Validation {
    let mut validation = Validation::new(Algorithm::RS256);
    let mut required = vec!["exp", "sub"];
    validation.leeway = 0;
    validation.validate_nbf = true;
    validation.validate_aud = config.audience.is_some();
    if let Some(audience) = &config.audience {
        required.push("aud");
        validation.set_audience(&[audience]);
    }
    if let Some(issuer) = &config.issuer {
        required.push("iss");
        validation.set_issuer(&[issuer]);
    }
    validation.set_required_spec_claims(&required);
    validation
}

fn issued_in_the_future(claims: &Value) -> bool {
    let issued_at = claims.get("iat").and_then(Value::as_f64);
    issued_at.is_some_and(|time| time.floor() > Utc::now().timestamp() as f64)
}

/// Skips keys of a kind that cannot verify RS256.
fn read_key(key: &Value) -> Option<(String, DecodingKey)> {
    let id = filled_text(key, "kid")?;
    let modulus = key.get("n")?.as_str()?;
    let exponent = key.get("e")?.as_str()?;
    let key = DecodingKey::from_rsa_components(modulus, exponent);
    Some((id, key.ok()?))
}

fn refused(message: &str, error: &jsonwebtoken::errors::Error) -> AppError {
    AppError::not_authenticated(&format!("{message}: {error}"))
}
