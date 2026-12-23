use super::AuthConfig;
use crate::http::{Api, read_json, send};
use crate::json::filled_text;
use async_trait::async_trait;
use cyberarche_application::ports::identity::ServiceTokens;
use cyberarche_application::{AppError, AppResult};
use parking_lot::Mutex;
use reqwest::{Client, StatusCode};
use std::time::{Duration, Instant};

const DEFAULT_LIFETIME: f64 = 300.0;
/// Tokens are replaced this long before they expire.
const MARGIN: Duration = Duration::from_secs(30);

struct Token {
    text: String,
    expires_at: Instant,
}

/// Client-credentials grant. A token is used until shortly before it expires.
pub struct ClientCredentials {
    api: Api,
    config: AuthConfig,
    current: Mutex<Option<Token>>,
}

impl ClientCredentials {
    pub fn new(config: &AuthConfig, http: Client) -> AppResult<Self> {
        Ok(Self {
            api: config.api(http)?,
            config: config.clone(),
            current: Mutex::default(),
        })
    }

    async fn fetch(&self) -> AppResult<Token> {
        let form = [
            ("grant_type", "client_credentials"),
            ("client_id", &self.config.client_id),
            ("client_secret", &self.config.client_secret),
        ];
        let url = self.api.url("api/v1/auth/oauth2/token", &[]);
        let requested_at = Instant::now();
        let response = send(self.api.http.post(url).form(&form)).await?;
        let refused = || AppError::not_authenticated("client-credentials grant failed");
        if response.status() != StatusCode::OK {
            return Err(refused());
        }
        let answer = read_json(response).await?;
        let lifetime = filled_text(&answer, "expires_in").and_then(|text| text.parse().ok());
        let lifetime = Duration::try_from_secs_f64(lifetime.unwrap_or(DEFAULT_LIFETIME));
        Ok(Token {
            text: filled_text(&answer, "access_token").ok_or_else(refused)?,
            expires_at: requested_at + lifetime.unwrap_or_default(),
        })
    }

    fn current(&self) -> Option<String> {
        let current = self.current.lock();
        let token = current.as_ref()?;
        (Instant::now() + MARGIN < token.expires_at).then(|| token.text.clone())
    }
}

#[async_trait]
impl ServiceTokens for ClientCredentials {
    async fn service_token(&self) -> AppResult<String> {
        if let Some(token) = self.current() {
            return Ok(token);
        }
        let token = self.fetch().await?;
        let text = token.text.clone();
        *self.current.lock() = Some(token);
        Ok(text)
    }
}

/// A fixed token from the settings.
pub struct StaticToken(pub String);

#[async_trait]
impl ServiceTokens for StaticToken {
    async fn service_token(&self) -> AppResult<String> {
        Ok(self.0.clone())
    }
}
