use super::AuthConfig;
use crate::http::{Api, read_json, send};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::identity::{Authorization, ServiceTokens};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;

/// Asks CyberdyneAuth for a decision. Anything but a clear yes is a no.
pub struct IamAuthorization {
    api: Api,
    service_tokens: Arc<dyn ServiceTokens>,
}

impl IamAuthorization {
    pub fn new(
        config: &AuthConfig,
        http: Client,
        service_tokens: Arc<dyn ServiceTokens>,
    ) -> AppResult<Self> {
        let api = config.api(http)?;
        Ok(Self {
            api,
            service_tokens,
        })
    }
}

#[async_trait]
impl Authorization for IamAuthorization {
    async fn evaluate(&self, user_id: &str, action: &str, resource: &str) -> AppResult<bool> {
        let token = self.service_tokens.service_token().await?;
        let request = self
            .api
            .http
            .post(self.api.url("api/v1/admin/iam/evaluate", &[]));
        let question = json!({"user_id": user_id, "action": action, "resource": resource});
        let response = send(request.bearer_auth(token).json(&question)).await?;
        if response.status() != StatusCode::OK {
            return Ok(false);
        }
        let answer = read_json(response).await?;
        Ok(answer.get("allowed").and_then(Value::as_bool) == Some(true))
    }
}
