use crate::error::AppResult;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub key: String,
    pub content: Vec<u8>,
    pub content_type: String,
}

#[async_trait]
pub trait BlobStorage: Send + Sync {
    async fn put(&self, blob: Blob) -> AppResult<()>;
    async fn get(&self, key: &str) -> AppResult<Option<Blob>>;
    async fn delete(&self, key: &str) -> AppResult<()>;
}
