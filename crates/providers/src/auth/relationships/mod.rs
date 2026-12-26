//! The relationship graph in Pyloros, the implementation of CyberdyneAuth
//! (relationship-permissions spec).

mod breaker;
mod renewal;
mod wire;

use super::AuthConfig;
use super::service_tokens::{ClientCredentials, GrantError};
use crate::http::Api;
use async_trait::async_trait;
use breaker::Breaker;
use cyberarche_application::AppResult;
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipError, RelationshipResult, Relationships,
    SCOPES,
};
use cyberarche_application::use_cases::access_rows::canonical_user;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, Relationship};
use renewal::Renewal;
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::timeout;

const MODEL: &str = "api/v1/clients/me/rebac/model";
const RELATIONSHIPS: &str = "api/v1/clients/me/rebac/relationships";
const BATCH: &str = "api/v1/clients/me/rebac/relationships/batch";
const BULK_CHECK: &str = "api/v1/clients/me/rebac/check/bulk";
/// The most that one page can have.
const PAGE_SIZE: &str = "1000";

#[derive(Debug, Clone)]
pub struct RelationshipLimits {
    /// For one call with checks, and for the wait until it can start.
    pub check_timeout: Duration,
    /// For any other call. A write that takes longer may still take effect.
    pub call_timeout: Duration,
    pub concurrent_checks: usize,
    /// After so many calls in a row without an answer none is made for `pause`.
    pub failures_in_a_row: u32,
    pub pause: Duration,
    /// A refused token is replaced only when it is this old.
    pub min_token_age: Duration,
}

impl Default for RelationshipLimits {
    fn default() -> Self {
        Self {
            check_timeout: Duration::from_secs(1),
            call_timeout: Duration::from_secs(10),
            concurrent_checks: 32,
            failures_in_a_row: 5,
            pause: Duration::from_secs(2),
            min_token_age: Duration::from_secs(30),
        }
    }
}

pub struct PylorosRelationships {
    api: Api,
    credentials: Arc<ClientCredentials>,
    limits: RelationshipLimits,
    checks: Semaphore,
    breaker: Breaker,
    renewal: Renewal,
}

/// An answer other than a failure of the service.
struct Reply {
    status: StatusCode,
    /// Null unless the body is JSON.
    body: Value,
}

impl Reply {
    fn error(&self) -> RelationshipError {
        wire::read_error(self.status, &self.body)
    }

    /// The body of a successful answer.
    fn ok(self) -> RelationshipResult<Value> {
        match self.status {
            StatusCode::OK => Ok(self.body),
            _ => Err(self.error()),
        }
    }
}

fn unavailable(reason: impl std::fmt::Display) -> RelationshipError {
    RelationshipError::Unavailable(reason.to_string())
}

fn unusable() -> RelationshipError {
    unavailable("the answer is not usable")
}

fn no_token(error: GrantError) -> RelationshipError {
    match error {
        GrantError::Refused(StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) => {
            RelationshipError::NotPermitted("the client credentials are not accepted".to_owned())
        }
        GrantError::Refused(status) => unavailable(format!("no service token, status {status}")),
        GrantError::NoAnswer(error) => unavailable(format!("no service token: {error:#}")),
    }
}

impl PylorosRelationships {
    pub fn new(
        config: &AuthConfig,
        http: Client,
        credentials: Arc<ClientCredentials>,
        limits: RelationshipLimits,
    ) -> AppResult<Self> {
        Ok(Self {
            api: config.api(http)?,
            renewal: Renewal::new(credentials.clone(), &limits),
            credentials,
            checks: Semaphore::new(limits.concurrent_checks),
            breaker: Breaker::new(limits.failures_in_a_row, limits.pause),
            limits,
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.api.http.request(method, self.api.url(path, &[]))
    }

    async fn token(&self) -> RelationshipResult<String> {
        if let Some(token) = self.credentials.current() {
            return Ok(token);
        }
        if let Some(token) = self.credentials.still_accepted() {
            self.renewal.begin_early();
            return Ok(token);
        }
        self.renewal.token().await
    }

    async fn call(&self, limit: Duration, request: RequestBuilder) -> RelationshipResult<Reply> {
        self.guarded(limit, self.send(request)).await
    }

    /// Runs a call unless the service has stopped answering, for no longer than `limit`.
    async fn guarded<T>(
        &self,
        limit: Duration,
        call: impl Future<Output = RelationshipResult<T>>,
    ) -> RelationshipResult<T> {
        if !self.breaker.admits() {
            return Err(unavailable("not asked after failures in a row"));
        }
        let result = timeout(limit, call).await;
        let result = result.unwrap_or_else(|_| Err(unavailable("the time is up")));
        let is_answered = !matches!(result, Err(RelationshipError::Unavailable(_)));
        self.breaker.record(is_answered);
        result
    }

    /// Sends the request, and once more if a newer token may help.
    async fn send(&self, request: RequestBuilder) -> RelationshipResult<Reply> {
        let again = request.try_clone();
        let token = self.token().await?;
        let reply = self.send_with(&token, request).await?;
        let is_refused = [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN].contains(&reply.status);
        match again {
            Some(request)
                if is_refused && self.credentials.give_up(&token, self.limits.min_token_age) =>
            {
                self.send_with(&self.token().await?, request).await
            }
            _ => Ok(reply),
        }
    }

    async fn send_with(&self, token: &str, request: RequestBuilder) -> RelationshipResult<Reply> {
        let response = crate::http::send(request.bearer_auth(token)).await;
        let response = response.map_err(|error| unavailable(format!("{error:#}")))?;
        let status = response.status();
        let body = response.bytes().await;
        let body = body.map_err(|error| unavailable(error.without_url()))?;
        let reply = Reply {
            status,
            body: serde_json::from_slice(&body).unwrap_or_default(),
        };
        match reply.error() {
            error @ RelationshipError::Unavailable(_) => Err(error),
            _ => Ok(reply),
        }
    }
}

#[async_trait]
impl Relationships for PylorosRelationships {
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        let request = self.request(Method::POST, BATCH).json(&wire::batch(batch));
        let reply = self.call(self.limits.call_timeout, request).await?;
        if reply.status == StatusCode::NO_CONTENT {
            return Ok(());
        }
        let refused = wire::read_refused(reply.status, &reply.body, batch);
        Err(refused.unwrap_or_else(|| reply.error()))
    }

    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>> {
        let limit = self.limits.check_timeout;
        let free = timeout(limit, self.checks.acquire()).await;
        let _permit = free.map_err(|_| unavailable("too many checks at once"))?;
        let request = self.request(Method::POST, BULK_CHECK);
        let request = request.json(&wire::bulk_check(user, checks));
        let answer = self.call(limit, request).await?.ok();
        if matches!(answer, Err(RelationshipError::Rejected(_))) && canonical_user(user).is_none() {
            // The service refuses the question about an id that no account can have.
            return Ok(vec![Decision::Denied; checks.len()]);
        }
        wire::read_decisions(&answer?, checks.len()).ok_or_else(unusable)
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        let mut found = BTreeSet::new();
        let mut cursor = None;
        loop {
            let filter = [
                ("object_type", object.kind.as_str()),
                ("object_id", &object.id),
                ("limit", PAGE_SIZE),
            ];
            let mut request = self.request(Method::GET, RELATIONSHIPS).query(&filter);
            if let Some(cursor) = cursor {
                request = request.query(&[("cursor", cursor)]);
            }
            let answer = self.call(self.limits.call_timeout, request).await?.ok()?;
            let (page, next) = wire::read_page(&answer).ok_or_else(unusable)?;
            found.extend(page);
            if next.is_none() {
                return Ok(found);
            }
            cursor = next;
        }
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        let request = self.request(Method::GET, MODEL);
        let reply = self.call(self.limits.call_timeout, request).await?;
        if reply.status == StatusCode::NOT_FOUND && !wire::is_missing_route(&reply.body) {
            return Ok(None);
        }
        let model = serde_json::from_value(reply.ok()?);
        model.map(Some).map_err(|_| unusable())
    }

    async fn write_model(&self, model: &RelationshipModel) -> RelationshipResult<()> {
        let request = self.request(Method::PUT, MODEL).json(model);
        let reply = self.call(self.limits.call_timeout, request).await?;
        match reply.status {
            StatusCode::NO_CONTENT => Ok(()),
            StatusCode::CONFLICT => Err(RelationshipError::Rejected(
                "stored relationships do not fit the new model".to_owned(),
            )),
            _ => Err(reply.error()),
        }
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        let granted = async { self.credentials.scopes().await.map_err(no_token) };
        let granted = self.guarded(self.limits.call_timeout, granted).await?;
        let is_missing = |scope: &&str| !granted.iter().any(|granted| granted == scope);
        Ok(SCOPES.into_iter().filter(is_missing).collect())
    }
}
