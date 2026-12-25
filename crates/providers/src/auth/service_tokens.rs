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
    /// Separated by spaces.
    scopes: String,
    requested_at: Instant,
    expires_at: Instant,
}

/// Why there is no token.
pub(super) enum GrantError {
    Refused(StatusCode),
    NoAnswer(anyhow::Error),
}

impl From<anyhow::Error> for GrantError {
    fn from(error: anyhow::Error) -> Self {
        Self::NoAnswer(error)
    }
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

    async fn fetch(&self) -> Result<Token, GrantError> {
        let form = [
            ("grant_type", "client_credentials"),
            ("client_id", &self.config.client_id),
            ("client_secret", &self.config.client_secret),
        ];
        let url = self.api.url("api/v1/auth/oauth2/token", &[]);
        let requested_at = Instant::now();
        let response = send(self.api.http.post(url).form(&form)).await?;
        let status = response.status();
        if status != StatusCode::OK {
            return Err(GrantError::Refused(status));
        }
        let answer = read_json(response).await?;
        let lifetime = filled_text(&answer, "expires_in").and_then(|text| text.parse().ok());
        let lifetime = Duration::try_from_secs_f64(lifetime.unwrap_or(DEFAULT_LIFETIME));
        Ok(Token {
            text: filled_text(&answer, "access_token").ok_or(GrantError::Refused(status))?,
            scopes: filled_text(&answer, "scope").unwrap_or_default(),
            requested_at,
            expires_at: requested_at + lifetime.unwrap_or_default(),
        })
    }

    pub(super) fn current(&self) -> Option<String> {
        let current = self.current.lock();
        let token = current.as_ref()?;
        (Instant::now() + MARGIN < token.expires_at).then(|| token.text.clone())
    }

    pub(super) async fn token(&self) -> Result<String, GrantError> {
        if let Some(token) = self.current() {
            return Ok(token);
        }
        let token = self.fetch().await?;
        let text = token.text.clone();
        *self.current.lock() = Some(token);
        Ok(text)
    }

    /// What the client may do now, from a new token. Tokens are asked for
    /// without naming scopes, and then have all that the client is allowed.
    pub(super) async fn scopes(&self) -> Result<Vec<String>, GrantError> {
        let token = self.fetch().await?;
        let scopes = token.scopes.split_whitespace().map(str::to_owned).collect();
        *self.current.lock() = Some(token);
        Ok(scopes)
    }

    /// Whether another token may do better than the one that was refused. One younger
    /// than `min_age` is kept, so that refusals do not use up the quota for tokens.
    pub(super) fn give_up(&self, refused: &str, min_age: Duration) -> bool {
        let mut current = self.current.lock();
        let is_young = current
            .as_ref()
            .is_some_and(|token| token.text == refused && token.requested_at.elapsed() < min_age);
        if !is_young {
            current.take_if(|token| token.text == refused);
        }
        !is_young
    }
}

#[async_trait]
impl ServiceTokens for ClientCredentials {
    async fn service_token(&self) -> AppResult<String> {
        self.token().await.map_err(|error| match error {
            GrantError::Refused(_) => {
                AppError::not_authenticated("client-credentials grant failed")
            }
            GrantError::NoAnswer(error) => error.into(),
        })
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
