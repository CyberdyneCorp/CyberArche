//! Personal API keys for external MCP clients (auth-integration spec). A key acts
//! strictly as its owner, and only its SHA-256 hash is stored.

use crate::ids::{TenantId, UserId};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

pub const KEY_PREFIX: &str = "cak_";
const SECRET_BYTES: usize = 32;
const DISPLAY_CHARS: usize = 8;

/// A new random secret; fails only when the system has no randomness.
pub fn generate_secret() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; SECRET_BYTES];
    getrandom::fill(&mut bytes)?;
    Ok(format!("{KEY_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

pub fn hash_secret(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

pub fn display_prefix(secret: &str) -> String {
    secret
        .chars()
        .take(KEY_PREFIX.len() + DISPLAY_CHARS)
        .chain(['…'])
        .collect()
}

pub fn looks_like_api_key(token: &str) -> bool {
    token.starts_with(KEY_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub id: String,
    pub tenant_id: TenantId,
    pub user_id: UserId,
    pub name: String,
    pub secret_hash: String,
    /// Non-secret display form, such as "cak_a1b2c3d4…".
    pub prefix: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
}

impl ApiKey {
    pub fn is_usable(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|expiry| now < expiry)
    }

    pub fn revoke(mut self, now: DateTime<Utc>) -> Self {
        self.revoked_at = Some(now);
        self
    }

    pub fn touched(mut self, now: DateTime<Utc>) -> Self {
        self.last_used_at = Some(now);
        self
    }
}
