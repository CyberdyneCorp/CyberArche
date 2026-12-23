use super::AuthConfig;
use crate::http::{Api, read_json, send};
use crate::json::filled_text;
use async_trait::async_trait;
use cyberarche_application::ports::identity::{AuthGateway, TokenPair};
use cyberarche_application::{AppError, AppResult};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};

pub struct CyberdyneGateway(Api);

impl CyberdyneGateway {
    pub fn new(config: &AuthConfig, http: Client) -> AppResult<Self> {
        Ok(Self(config.api(http)?))
    }

    async fn exchange(&self, path: &str, body: &Value, refusal: &str) -> AppResult<TokenPair> {
        let request = self.0.http.post(self.0.url(path, &[])).json(body);
        let response = send(request).await?;
        if response.status() != StatusCode::OK {
            return Err(AppError::not_authenticated(refusal));
        }
        let answer = read_json(response).await?;
        let token = |field| {
            let missing = || AppError::not_authenticated("auth service returned no tokens");
            filled_text(&answer, field).ok_or_else(missing)
        };
        Ok(TokenPair {
            access_token: token("access_token")?,
            refresh_token: token("refresh_token")?,
        })
    }
}

#[async_trait]
impl AuthGateway for CyberdyneGateway {
    async fn password_login(&self, email: &str, password: &str) -> AppResult<TokenPair> {
        let body = json!({"email": email, "password": password});
        let refusal = "invalid credentials";
        self.exchange("api/v1/auth/login", &body, refusal).await
    }

    async fn refresh(&self, refresh_token: &str) -> AppResult<TokenPair> {
        let body = json!({"refresh_token": refresh_token});
        let refusal = "refresh token rejected";
        self.exchange("api/v1/auth/refresh", &body, refusal).await
    }
}
