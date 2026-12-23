//! The OpenAI images API.

use crate::http::{Api, client, read_json, send};
use crate::json::filled_text;
use anyhow::{Context, anyhow};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cyberarche_application::AppResult;
use cyberarche_application::ports::images::{GeneratedImage, ImageGeneration};
use serde_json::{Value, json};
use std::time::Duration;

const DEFAULT_BASE: &str = "https://api.openai.com/v1";
/// gpt-image-1 often needs 30 to 60 seconds, during which nothing is sent.
pub const IMAGE_TIMEOUT: Duration = Duration::from_secs(120);

pub struct OpenAiImages {
    api: Api,
    api_key: String,
    model: String,
}

impl OpenAiImages {
    /// An empty base URL means OpenAI itself.
    pub fn new(base_url: &str, api_key: &str, model: &str, timeout: Duration) -> AppResult<Self> {
        let base_url = if base_url.is_empty() {
            DEFAULT_BASE
        } else {
            base_url
        };
        Ok(Self {
            api: Api::new(client(timeout)?, base_url)?,
            api_key: api_key.to_owned(),
            model: model.to_owned(),
        })
    }
}

#[async_trait]
impl ImageGeneration for OpenAiImages {
    async fn generate(&self, prompt: &str, size: &str) -> AppResult<GeneratedImage> {
        let request = self.api.http.post(self.api.url("images/generations", &[]));
        let body = json!({"model": self.model, "prompt": prompt, "size": size, "n": 1});
        let response = send(request.bearer_auth(&self.api_key).json(&body)).await?;
        let status = response.status();
        let answer = read_json(response).await;
        if !status.is_success() {
            return Err(refusal(status.as_u16(), &answer.unwrap_or_default()).into());
        }
        let content = filled_text(&answer?["data"][0], "b64_json");
        let content = content.context("image response had no base64 payload")?;
        Ok(GeneratedImage {
            content: STANDARD.decode(content).context("unreadable image")?,
            content_type: "image/png".to_owned(),
        })
    }
}

/// The provider's reason, such as its content policy, so that the agent can
/// explain the failure.
fn refusal(status: u16, answer: &Value) -> anyhow::Error {
    match filled_text(&answer["error"], "message") {
        Some(message) => anyhow!(message),
        None => anyhow!("image provider returned HTTP {status}"),
    }
}
