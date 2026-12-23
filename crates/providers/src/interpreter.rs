//! The Cyberdyne Python Interpreter. It captures open matplotlib figures by
//! itself, so code is sent unchanged.

use crate::http::{Api, send, send_json};
use crate::json::{filled_text, list, objects, optional_text, text};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::code_exec::{CodeExecution, CodeExecutionResult, CodeImage};
use cyberarche_application::ports::identity::ServiceTokens;
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

const IMAGE_EXTENSIONS: [&str; 6] = [".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp"];

pub struct CyberdyneInterpreter {
    api: Api,
    tokens: Arc<dyn ServiceTokens>,
}

impl CyberdyneInterpreter {
    pub fn new(base_url: &str, http: Client, tokens: Arc<dyn ServiceTokens>) -> AppResult<Self> {
        let api = Api::new(http, base_url)?;
        Ok(Self { api, tokens })
    }

    async fn post(&self, token: &str, path: &str, body: &Value) -> AppResult<Value> {
        let request = self.api.http.post(self.api.url(path, &[]));
        send_json(request.bearer_auth(token).json(body)).await
    }

    async fn download_images(
        &self,
        token: &str,
        session: &str,
        names: Vec<String>,
    ) -> AppResult<Vec<CodeImage>> {
        let mut images: Vec<CodeImage> = Vec::new();
        for name in names {
            let image = self.download_image(token, session, name).await?;
            // One figure can be listed under two names.
            let is_new = |image: &CodeImage| images.iter().all(|i| i.content != image.content);
            images.extend(image.filter(is_new));
        }
        Ok(images)
    }

    async fn download_image(
        &self,
        token: &str,
        session: &str,
        filename: String,
    ) -> AppResult<Option<CodeImage>> {
        // A name may contain folders.
        let segments: Vec<_> = std::iter::once(session)
            .chain(filename.split('/'))
            .collect();
        let path = format!("files{}", "/{}".repeat(segments.len()));
        let request = self.api.http.get(self.api.url(&path, &segments));
        let response = send(request.bearer_auth(token)).await?;
        if response.status() != StatusCode::OK {
            return Ok(None);
        }
        let content_type = response.headers().get(CONTENT_TYPE);
        let content_type = content_type.and_then(|value| value.to_str().ok());
        let content_type = content_type.unwrap_or("image/png").to_owned();
        let content = response.bytes().await.context("cannot download a figure")?;
        Ok((!content.is_empty()).then(|| CodeImage {
            filename,
            content: content.into(),
            content_type,
        }))
    }
}

#[async_trait]
impl CodeExecution for CyberdyneInterpreter {
    async fn run(&self, code: &str) -> AppResult<CodeExecutionResult> {
        let token = self.tokens.service_token().await?;
        let session = self.post(&token, "sessions", &json!({})).await?;
        let session = filled_text(&session, "session_id").context("no interpreter session")?;
        let request = json!({"code": code, "session_id": session, "restricted": true});
        let answer = self.post(&token, "execute", &request).await?;
        let images = self.download_images(&token, &session, image_names(&answer));
        Ok(CodeExecutionResult {
            images: images.await?,
            success: answer.get("success").and_then(Value::as_bool) == Some(true),
            stdout: text(&answer, "stdout"),
            stderr: text(&answer, "stderr"),
            result: optional_text(&answer, "result"),
            error: optional_text(&answer, "error"),
            tables: read_tables(&answer),
        })
    }
}

fn read_tables(answer: &Value) -> Vec<String> {
    let outputs = objects(answer, "rich_outputs").filter(|output| {
        let mime = text(output, "mime_type");
        mime.starts_with("text/") || mime.starts_with("application/json")
    });
    outputs
        .filter_map(|output| filled_text(output, "text"))
        .collect()
}

/// The names of the figures among the outputs and files, each once.
fn image_names(answer: &Value) -> Vec<String> {
    let outputs = objects(answer, "rich_outputs")
        .filter(|output| text(output, "mime_type").starts_with("image/"))
        .filter_map(|output| filled_text(output, "artifact"));
    let files = list(answer, "artifacts")
        .iter()
        .filter_map(|file| match file {
            Value::String(name) => Some(name.clone()),
            file => filled_text(file, "name"),
        })
        .filter(|name| {
            let name = name.to_lowercase();
            IMAGE_EXTENSIONS
                .iter()
                .any(|extension| name.ends_with(extension))
        });
    let mut seen = HashSet::new();
    let names = outputs.chain(files);
    names.filter(|name| seen.insert(name.clone())).collect()
}
