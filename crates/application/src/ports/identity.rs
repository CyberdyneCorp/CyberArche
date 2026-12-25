//! Token verification and the organization directory.

use crate::error::AppResult;
use async_trait::async_trait;
use std::collections::BTreeSet;

/// Verified claims from an access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    pub subject: String,
    pub tenant_id: String,
    pub email: Option<String>,
    pub scopes: BTreeSet<String>,
    pub is_service: bool,
}

#[async_trait]
pub trait TokenVerifier: Send + Sync {
    /// Fails with `NotAuthenticated` for an invalid or expired token.
    async fn verify(&self, token: &str) -> AppResult<Claims>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryUser {
    pub id: String,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryPage {
    pub users: Vec<DirectoryUser>,
    pub total: usize,
    pub page: usize,
    pub page_size: usize,
}

#[async_trait]
pub trait Directory: Send + Sync {
    /// One page (from 1) of an organization's users. Fails with
    /// `UpstreamUnavailable` when the identity provider cannot answer.
    async fn list_org_users(
        &self,
        org_id: &str,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> AppResult<DirectoryPage>;

    /// A user of an organization, active or not. `None` means that the directory
    /// has no such user there. Whenever that is not certain this fails with
    /// `UpstreamUnavailable`.
    async fn find_member(&self, org_id: &str, user_id: &str) -> AppResult<Option<DirectoryUser>>;
}

/// A token with which the service itself calls other services.
#[async_trait]
pub trait ServiceTokens: Send + Sync {
    async fn service_token(&self) -> AppResult<String>;
}

#[derive(Clone, PartialEq, Eq)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
}

/// Exchanges credentials for the web app, which cannot call the identity
/// provider itself. Refusals are `NotAuthenticated`.
#[async_trait]
pub trait AuthGateway: Send + Sync {
    async fn password_login(&self, email: &str, password: &str) -> AppResult<TokenPair>;
    async fn refresh(&self, refresh_token: &str) -> AppResult<TokenPair>;
}

/// Policy decisions of the identity provider. Workspace roles are checked by
/// the use cases.
#[async_trait]
pub trait Authorization: Send + Sync {
    async fn evaluate(&self, user_id: &str, action: &str, resource: &str) -> AppResult<bool>;
}
