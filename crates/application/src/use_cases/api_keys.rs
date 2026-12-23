//! Personal API keys, and accepting them wherever a token is accepted
//! (auth-integration spec).

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::api_keys::ApiKeyRepository;
use crate::ports::identity::{Claims, TokenVerifier};
use crate::ports::telemetry::{Clock, IdGenerator};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::api_keys::{
    ApiKey, display_prefix, generate_secret, hash_secret, looks_like_api_key,
};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The only time the secret itself is available.
pub struct CreatedApiKey {
    pub key: ApiKey,
    pub secret: String,
}

pub struct ApiKeyUseCases {
    pub keys: Arc<dyn ApiKeyRepository>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl ApiKeyUseCases {
    pub async fn create(
        &self,
        caller: &CallerContext,
        name: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> AppResult<CreatedApiKey> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::validation("api key name must not be empty"));
        }
        let secret = generate_secret()
            .map_err(|error| anyhow::anyhow!("cannot generate an api key: {error}"))?;
        let key = ApiKey {
            id: self.ids.new_id(),
            tenant_id: caller.tenant_id.clone(),
            user_id: caller.user_id.clone(),
            name: name.to_owned(),
            secret_hash: hash_secret(&secret),
            prefix: display_prefix(&secret),
            created_at: self.clock.now(),
            expires_at,
            revoked_at: None,
            last_used_at: None,
        };
        self.keys.add(&key).await?;
        Ok(CreatedApiKey { key, secret })
    }

    pub async fn list(&self, caller: &CallerContext) -> AppResult<Vec<ApiKey>> {
        self.keys
            .list_for_user(&caller.tenant_id, &caller.user_id)
            .await
    }

    pub async fn revoke(&self, caller: &CallerContext, id: &str) -> AppResult<ApiKey> {
        let key = self
            .keys
            .get(&caller.user_id, id)
            .await?
            .ok_or_else(|| AppError::not_found("api key not found"))?;
        let revoked = key.revoke(self.clock.now());
        self.keys.update(&revoked).await?;
        Ok(revoked)
    }
}

/// Resolves `cak_…` secrets as API keys and leaves other tokens to `inner`.
pub struct CompositeTokenVerifier {
    pub keys: Arc<dyn ApiKeyRepository>,
    pub inner: Arc<dyn TokenVerifier>,
    pub clock: Arc<dyn Clock>,
}

#[async_trait]
impl TokenVerifier for CompositeTokenVerifier {
    async fn verify(&self, token: &str) -> AppResult<Claims> {
        if !looks_like_api_key(token) {
            return self.inner.verify(token).await;
        }
        let now = self.clock.now();
        let key = self
            .keys
            .by_hash(&hash_secret(token))
            .await?
            .filter(|key| key.is_usable(now))
            .ok_or_else(|| AppError::not_authenticated("api key is invalid, revoked, or expired"))?
            .touched(now);
        self.keys.update(&key).await?;
        Ok(Claims {
            subject: key.user_id.to_string(),
            tenant_id: key.tenant_id.to_string(),
            email: None,
            scopes: BTreeSet::new(),
            is_service: false,
        })
    }
}
