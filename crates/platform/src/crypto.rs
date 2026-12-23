//! Encryption of stored credentials. Keys and ciphertext stay compatible with
//! the Python service, which read keys with a lenient base64 decoder.

use anyhow::{Context, anyhow, ensure};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE;
use cyberarche_application::AppResult;
use cyberarche_application::ports::mcp::SecretBox;
use fernet::Fernet;
use sha2::{Digest, Sha256};

/// A shorter passphrase could be found by brute force.
const MIN_SECRET_LENGTH: usize = 32;
const KEY_LENGTH: usize = 32;

pub struct FernetSecretBox(Fernet);

impl FernetSecretBox {
    /// Uses a Fernet key as it is, and derives one from a long passphrase.
    pub fn new(secret: &str) -> AppResult<Self> {
        let key = URL_SAFE.encode(key_bytes(secret)?);
        let fernet = Fernet::new(&key).ok_or_else(|| anyhow!("invalid encryption key"))?;
        Ok(Self(fernet))
    }
}

fn key_bytes(secret: &str) -> anyhow::Result<Vec<u8>> {
    if let Some(key) = decode_leniently(secret).filter(|key| key.len() == KEY_LENGTH) {
        return Ok(key);
    }
    ensure!(
        secret.chars().count() >= MIN_SECRET_LENGTH,
        "connector encryption key must be a 32-byte urlsafe-base64 Fernet key \
         or at least {MIN_SECRET_LENGTH} characters"
    );
    Ok(Sha256::digest(secret).to_vec())
}

/// Decodes as Python's `urlsafe_b64decode` does: other characters are skipped
/// and the text ends at its padding.
fn decode_leniently(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() {
        return None;
    }
    let mut symbols = String::new();
    let mut padding = 0;
    for symbol in text.chars() {
        let used = symbols.len() % 4;
        match symbol {
            '=' if used >= 2 => padding += 1,
            '+' => symbols.push('-'),
            '/' => symbols.push('_'),
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' => symbols.push(symbol),
            _ => continue,
        }
        if symbol != '=' {
            padding = 0;
        } else if used + padding >= 4 {
            break;
        }
    }
    symbols.extend(std::iter::repeat_n('=', padding));
    let lenient = base64::engine::GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        base64::engine::GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
    );
    lenient.decode(symbols).ok()
}

impl SecretBox for FernetSecretBox {
    fn encrypt(&self, plaintext: &str) -> Vec<u8> {
        self.0.encrypt(plaintext.as_bytes()).into_bytes()
    }

    fn decrypt(&self, ciphertext: &[u8]) -> AppResult<String> {
        let token = std::str::from_utf8(ciphertext).context("unreadable ciphertext")?;
        let plaintext = self.0.decrypt(token);
        let plaintext = plaintext.map_err(|_| anyhow!("the secret cannot be decrypted"))?;
        Ok(String::from_utf8(plaintext).context("the secret is not text")?)
    }
}
