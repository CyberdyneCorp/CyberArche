use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::api_keys::ApiKey;
use cyberarche_domain::ids::{TenantId, UserId};

#[async_trait]
pub trait ApiKeyRepository: Send + Sync {
    async fn add(&self, key: &ApiKey) -> AppResult<()>;
    async fn by_hash(&self, secret_hash: &str) -> AppResult<Option<ApiKey>>;
    async fn get(&self, user: &UserId, id: &str) -> AppResult<Option<ApiKey>>;
    async fn list_for_user(&self, tenant: &TenantId, user: &UserId) -> AppResult<Vec<ApiKey>>;
    /// Stores the revocation and last-used times.
    async fn update(&self, key: &ApiKey) -> AppResult<()>;
}
