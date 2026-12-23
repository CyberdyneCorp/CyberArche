//! The CyberdyneRAG API (rag-knowledge spec).

use crate::http::{Api, send, send_json, send_ok};
use crate::json::{filled_text, optional_text, text};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::ports::identity::ServiceTokens;
use cyberarche_application::ports::rag::{Rag, RagQueryMode, RagTask, RagTaskStatus};
use cyberarche_application::{AppError, AppResult};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde_json::json;
use std::sync::Arc;

pub struct CyberdyneRag {
    api: Api,
    tokens: Arc<dyn ServiceTokens>,
}

impl CyberdyneRag {
    pub fn new(base_url: &str, http: Client, tokens: Arc<dyn ServiceTokens>) -> AppResult<Self> {
        let api = Api::new(http, base_url)?;
        Ok(Self { api, tokens })
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        values: &[&str],
    ) -> AppResult<RequestBuilder> {
        let token = self.tokens.service_token().await?;
        let request = self.api.http.request(method, self.api.url(path, values));
        Ok(request.bearer_auth(token))
    }
}

#[async_trait]
impl Rag for CyberdyneRag {
    async fn ensure_project(&self, slug: &str, name: &str) -> AppResult<()> {
        let path = "api/v1/projects/{}";
        let find = self.request(Method::GET, path, &[slug]).await?;
        if send(find).await?.status() == StatusCode::OK {
            return Ok(());
        }
        let create = self.request(Method::POST, "api/v1/projects/", &[]).await?;
        let created = send(create.json(&json!({"slug": slug, "name": name}))).await?;
        match created.status() {
            // A conflict means that someone else has just created it.
            StatusCode::OK | StatusCode::CREATED | StatusCode::CONFLICT => Ok(()),
            status => {
                let status = status.as_u16();
                let message = format!("RAG project provisioning failed ({status})");
                Err(AppError::conflict(&message))
            }
        }
    }

    async fn upload(
        &self,
        slug: &str,
        filename: &str,
        content: &[u8],
        content_type: &str,
    ) -> AppResult<RagTask> {
        let file = Part::bytes(content.to_vec()).file_name(filename.to_owned());
        let file = file
            .mime_str(content_type)
            .context("invalid content type")?;
        // The plain name, not the encoded `filename*`, which not every server reads.
        let form = Form::new().percent_encode_noop().part("files", file);
        let path = "api/v1/projects/{}/documents/upload";
        let request = self.request(Method::POST, path, &[slug]).await?;
        let answer = send_json(request.multipart(form)).await?;
        Ok(RagTask {
            task_id: filled_text(&answer, "task_id").context("RAG returned no task")?,
            status: RagTaskStatus::Processing,
            error: None,
        })
    }

    async fn task_status(&self, slug: &str, task_id: &str) -> AppResult<RagTask> {
        let path = "api/v1/projects/{}/tasks/{}";
        let request = self.request(Method::GET, path, &[slug, task_id]).await?;
        let answer = send_json(request).await.map_err(|error| {
            let is_missing = error.upstream_status() == Some(404);
            if is_missing {
                AppError::not_found("RAG task not found")
            } else {
                error
            }
        })?;
        let status = text(&answer, "status").parse::<RagTaskStatus>();
        Ok(RagTask {
            task_id: task_id.to_owned(),
            status: status.map_err(|error| anyhow::anyhow!("RAG task: {error}"))?,
            error: optional_text(&answer, "error_message"),
        })
    }

    async fn query(&self, slug: &str, query: &str, mode: RagQueryMode) -> AppResult<String> {
        let path = "api/v1/projects/{}/queries/sync";
        let request = self.request(Method::GET, path, &[slug]).await?;
        let request = request.query(&[("query", query), ("mode", mode.as_str())]);
        let answer = send_json(request).await?;
        let result = filled_text(&answer, "result").or_else(|| filled_text(&answer, "response"));
        Ok(result.unwrap_or_default())
    }

    async fn delete_datasource(&self, slug: &str, filename: &str) -> AppResult<()> {
        let path = "api/v1/projects/{}/datasources/{}";
        let request = self
            .request(Method::DELETE, path, &[slug, filename])
            .await?;
        match send_ok(request).await {
            Err(error) if error.upstream_status() != Some(404) => Err(error),
            _ => Ok(()),
        }
    }
}
