use super::AuthConfig;
use crate::http::{Api, read_json, send};
use crate::json::{filled_text, objects, optional_text};
use async_trait::async_trait;
use cyberarche_application::ports::identity::{
    Directory, DirectoryPage, DirectoryUser, ServiceTokens,
};
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::DomainError;
use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::sync::Arc;

/// Lists an organization's users with the service's own token, which has the
/// `directory:read` grant. The web app falls back to plain ids when this fails.
pub struct CyberdyneDirectory {
    api: Api,
    service_tokens: Arc<dyn ServiceTokens>,
}

impl CyberdyneDirectory {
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

fn unavailable(message: String) -> AppError {
    DomainError::UpstreamUnavailable(message).into()
}

fn unreachable(error: impl std::fmt::Display) -> AppError {
    tracing::warn!(%error, "cannot read the user directory");
    unavailable("user directory unreachable".to_owned())
}

#[async_trait]
impl Directory for CyberdyneDirectory {
    async fn list_org_users(
        &self,
        org_id: &str,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> AppResult<DirectoryPage> {
        let token = self.service_tokens.service_token().await;
        let url = self.api.url("api/v1/orgs/{}/members", &[org_id]);
        let mut request = self
            .api
            .http
            .get(url)
            .bearer_auth(token.map_err(unreachable)?);
        request = request.query(&[("page", page), ("page_size", page_size)]);
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            request = request.query(&[("search", search)]);
        }
        let response = send(request).await.map_err(unreachable)?;
        match response.status() {
            StatusCode::OK => {
                let answer = read_json(response).await.map_err(unreachable)?;
                Ok(read_page(&answer, page, page_size))
            }
            // An unknown organization is an empty one, not an outage.
            StatusCode::NOT_FOUND => Ok(read_page(&Value::Null, page, page_size)),
            status => {
                let status = status.as_u16();
                Err(unavailable(format!("user directory returned {status}")))
            }
        }
    }
}

fn read_page(answer: &Value, page: usize, page_size: usize) -> DirectoryPage {
    let users: Vec<_> = objects(answer, "members").filter_map(read_user).collect();
    let number = |field, default| {
        let number = answer.get(field).and_then(Value::as_u64);
        number
            .and_then(|number| number.try_into().ok())
            .unwrap_or(default)
    };
    DirectoryPage {
        total: number("total", users.len()),
        page: number("page", page),
        page_size: number("page_size", page_size),
        users,
    }
}

fn read_user(member: &Value) -> Option<DirectoryUser> {
    Some(DirectoryUser {
        id: filled_text(member, "id")?,
        email: optional_text(member, "email"),
        avatar_url: optional_text(member, "avatar_url"),
        is_active: match member.get("is_active") {
            Some(active) => active.as_bool().unwrap_or(false),
            None => true,
        },
    })
}
