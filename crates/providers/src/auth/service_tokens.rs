use super::AuthConfig;
use crate::http::{Api, read_json, send};
use crate::json::filled_text;
use anyhow::anyhow;
use async_trait::async_trait;
use cyberarche_application::ports::identity::ServiceTokens;
use cyberarche_application::{AppError, AppResult};
use parking_lot::Mutex;
use reqwest::{Client, StatusCode};
use std::time::{Duration, Instant};

const DEFAULT_LIFETIME: f64 = 300.0;
/// Tokens are replaced this long before they expire.
const MARGIN: Duration = Duration::from_secs(30);
/// Where the new one is fetched meanwhile, the old one is used until so long before.
const LAST_USE: Duration = Duration::from_secs(5);
/// Scopes of relationships, which decide who has access.
const RELATIONSHIP_SCOPES: &str = "rebac:";

struct Token {
    text: String,
    /// Separated by spaces.
    scopes: String,
    requested_at: Instant,
    expires_at: Instant,
}

impl Token {
    fn reaches_relationships(&self) -> bool {
        self.scopes
            .split_whitespace()
            .any(|scope| scope.starts_with(RELATIONSHIP_SCOPES))
    }

    fn other_scopes(&self) -> String {
        let scopes = self.scopes.split_whitespace();
        let others: Vec<_> = scopes
            .filter(|scope| !scope.starts_with(RELATIONSHIP_SCOPES))
            .collect();
        others.join(" ")
    }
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

/// Client-credentials grant. A token is used until shortly before it expires. It has all
/// scopes of the client, so it is only for the identity service itself: other services
/// get [`SharedCredentials`].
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

    /// Without `scopes` the token has all that the client is allowed.
    async fn fetch(&self, scopes: Option<&str>) -> Result<Token, GrantError> {
        let mut form = vec![
            ("grant_type", "client_credentials"),
            ("client_id", &self.config.client_id),
            ("client_secret", &self.config.client_secret),
        ];
        form.extend(scopes.map(|scopes| ("scope", scopes)));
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
        self.valid_for(MARGIN)
    }

    /// The token as long as it is accepted, also when it is time for another one.
    pub(super) fn still_accepted(&self) -> Option<String> {
        self.valid_for(LAST_USE)
    }

    fn valid_for(&self, time: Duration) -> Option<String> {
        let current = self.current.lock();
        let token = current.as_ref()?;
        (Instant::now() + time < token.expires_at).then(|| token.text.clone())
    }

    pub(super) async fn token(&self) -> Result<String, GrantError> {
        if let Some(token) = self.current() {
            return Ok(token);
        }
        Ok(self.keep(self.fetch(None).await?))
    }

    fn keep(&self, token: Token) -> String {
        let text = token.text.clone();
        *self.current.lock() = Some(token);
        text
    }

    /// What the client may do now, from a new token.
    pub(super) async fn scopes(&self) -> Result<Vec<String>, GrantError> {
        let token = self.fetch(None).await?;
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

/// The same grant for tokens that also go to other services. They never have the scopes
/// of relationships, with which those services could change who has access.
pub struct SharedCredentials(ClientCredentials);

impl SharedCredentials {
    pub fn new(config: &AuthConfig, http: Client) -> AppResult<Self> {
        ClientCredentials::new(config, http).map(Self)
    }

    async fn token(&self) -> Result<String, GrantError> {
        if let Some(token) = self.0.current() {
            return Ok(token);
        }
        let mut token = self.0.fetch(None).await?;
        if token.reaches_relationships() {
            token = self.fetch_without_relationships(&token).await?;
        }
        Ok(self.0.keep(token))
    }

    async fn fetch_without_relationships(&self, full: &Token) -> Result<Token, GrantError> {
        let others = full.other_scopes();
        // Asking for no scopes would give all of them.
        if others.is_empty() {
            return Err(anyhow!("the client has no scopes besides those of relationships").into());
        }
        let token = self.0.fetch(Some(&others)).await?;
        if token.reaches_relationships() {
            return Err(anyhow!("the token has scopes of relationships unasked").into());
        }
        Ok(token)
    }
}

#[async_trait]
impl ServiceTokens for SharedCredentials {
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
