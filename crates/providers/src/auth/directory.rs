use super::AuthConfig;
use crate::http::{Api, read_json, send};
use crate::json::{filled_text, objects, optional_text};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use cyberarche_application::ports::identity::{
    Directory, DirectoryPage, DirectoryUser, ServiceTokens,
};
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::DomainError;
use parking_lot::Mutex;
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

const LOOKUP_PAGE_SIZE: usize = 200;
/// Looking for one user stops after 5,000.
const MAX_LOOKUP_PAGES: usize = 25;
/// So an invitation right after a search needs no further request.
const KNOWN_FOR: TimeDelta = TimeDelta::seconds(60);

/// Lists an organization's users with the service's own token, which has the
/// `directory:read` grant.
pub struct CyberdyneDirectory {
    api: Api,
    service_tokens: Arc<dyn ServiceTokens>,
    clock: Arc<dyn Clock>,
    known: Mutex<KnownMembers>,
}

impl CyberdyneDirectory {
    pub fn new(
        config: &AuthConfig,
        http: Client,
        service_tokens: Arc<dyn ServiceTokens>,
        clock: Arc<dyn Clock>,
    ) -> AppResult<Self> {
        let api = config.api(http)?;
        Ok(Self {
            api,
            service_tokens,
            clock,
            known: Mutex::default(),
        })
    }

    async fn fetch(&self, request: RequestBuilder) -> AppResult<Value> {
        let token = self.service_tokens.service_token().await;
        let request = request.bearer_auth(token.map_err(unreachable)?);
        let response = send(request).await.map_err(unreachable)?;
        // An unknown organization is no answer either: an empty one has the caller.
        if response.status() != StatusCode::OK {
            let status = response.status().as_u16();
            return Err(unavailable(format!("user directory returned {status}")));
        }
        let answer = read_json(response).await.map_err(unreachable)?;
        if !answer.get("members").is_some_and(Value::is_array) {
            return Err(unreachable("an answer without members"));
        }
        Ok(answer)
    }
}

/// Active users that the directory listed lately, by organization and id.
#[derive(Default)]
struct KnownMembers(HashMap<(String, String), (DirectoryUser, DateTime<Utc>)>);

impl KnownMembers {
    fn note(&mut self, org_id: &str, users: &[DirectoryUser], now: DateTime<Utc>) {
        self.0.retain(|_, (_, seen_at)| is_recent(*seen_at, now));
        for user in users {
            let key = (org_id.to_owned(), user.id.clone());
            match user.is_active {
                true => self.0.insert(key, (user.clone(), now)),
                false => self.0.remove(&key),
            };
        }
    }

    fn get(&self, org_id: &str, user_id: &str, now: DateTime<Utc>) -> Option<DirectoryUser> {
        let (user, seen_at) = self.0.get(&(org_id.to_owned(), user_id.to_owned()))?;
        is_recent(*seen_at, now).then(|| user.clone())
    }
}

fn is_recent(seen_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - seen_at < KNOWN_FOR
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
        let url = self.api.url("api/v1/orgs/{}/members", &[org_id]);
        let request = self.api.http.get(url);
        let mut request = request.query(&[("page", page), ("page_size", page_size)]);
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            request = request.query(&[("search", search)]);
        }
        let answer = self.fetch(request).await?;
        let page = read_page(&answer, page, page_size);
        let now = self.clock.now();
        self.known.lock().note(org_id, &page.users, now);
        Ok(page)
    }

    /// The service cannot be asked for one user, so this reads the pages.
    async fn find_member(&self, org_id: &str, user_id: &str) -> AppResult<Option<DirectoryUser>> {
        let known = self.known.lock().get(org_id, user_id, self.clock.now());
        if known.is_some() {
            return Ok(known);
        }
        let mut seen = 0;
        for page in 1..=MAX_LOOKUP_PAGES {
            let listed = self.list_org_users(org_id, None, page, LOOKUP_PAGE_SIZE);
            let DirectoryPage { users, total, .. } = listed.await?;
            seen += users.len();
            let is_last = users.is_empty() || seen >= total;
            let found = users.into_iter().find(|user| user.id == user_id);
            if found.is_some() || is_last {
                return Ok(found);
            }
        }
        Err(unavailable(
            "the organization is too large to look for one user".to_owned(),
        ))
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
