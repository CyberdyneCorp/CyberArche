use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::ids::{DocumentId, ShareLinkId};
use cyberarche_domain::sharing::{Comment, ShareLink};

#[async_trait]
pub trait ShareLinkRepository: Send + Sync {
    async fn add(&self, link: &ShareLink) -> AppResult<()>;
    async fn get(&self, id: &ShareLinkId) -> AppResult<Option<ShareLink>>;
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<ShareLink>>;
    async fn update(&self, link: &ShareLink) -> AppResult<()>;
}

#[async_trait]
pub trait CommentRepository: Send + Sync {
    async fn add(&self, comment: &Comment) -> AppResult<()>;
    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Comment>>;
    /// Oldest first.
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Comment>>;
    async fn update(&self, comment: &Comment) -> AppResult<()>;
}
