use super::BASE64;
use anyhow::Context;
use base64::Engine;
use chrono::Utc;
use cyberarche_application::AppResult;
use p256::SecretKey;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use reqwest::Url;
use serde_json::json;
use std::path::Path;

const LIFETIME_SECONDS: i64 = 12 * 60 * 60;

/// Identifies this server to push services (RFC 8292).
pub struct VapidKey(SigningKey);

impl VapidKey {
    /// Reads a key in base64, either the 32 bytes themselves or DER, or the path
    /// of a file with a key in PEM or in base64.
    pub fn new(key: &str) -> AppResult<Self> {
        let content = if Path::new(key).is_file() {
            std::fs::read_to_string(key).context("cannot read the VAPID key file")?
        } else {
            key.to_owned()
        };
        Ok(Self(
            read_key(&content).context("invalid VAPID private key")?,
        ))
    }

    /// The header for a request to the push service at `endpoint`.
    pub(super) fn authorization(&self, endpoint: &Url, subject: &str) -> String {
        let claims = json!({
            "aud": endpoint.origin().ascii_serialization(),
            "exp": Utc::now().timestamp() + LIFETIME_SECONDS,
            "sub": subject,
        });
        let header = json!({"typ": "JWT", "alg": "ES256"});
        let encode = |part: String| BASE64.encode(part);
        let signed = format!(
            "{}.{}",
            encode(header.to_string()),
            encode(claims.to_string())
        );
        let signature: Signature = self.0.sign(signed.as_bytes());
        let signature = BASE64.encode(signature.to_bytes());
        let public = self.0.verifying_key().to_sec1_point(false);
        let public = BASE64.encode(public.as_bytes());
        format!("vapid t={signed}.{signature},k={public}")
    }
}

fn read_key(text: &str) -> anyhow::Result<SigningKey> {
    let lines = text.lines().map(str::trim);
    let base64: String = lines.filter(|line| !line.starts_with("-----")).collect();
    let base64 = base64.replace('+', "-").replace('/', "_");
    let bytes = BASE64.decode(base64)?;
    let key = if bytes.len() == 32 {
        SecretKey::from_slice(&bytes)?
    } else {
        SecretKey::from_pkcs8_der(&bytes).or_else(|_| SecretKey::from_sec1_der(&bytes))?
    };
    Ok(key.into())
}
