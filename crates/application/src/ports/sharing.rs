use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId};
use cyberarche_domain::sharing::{Comment, ShareLink, ShareLinkOpening};

#[async_trait]
pub trait ShareLinkRepository: Send + Sync {
    async fn add(&self, link: &ShareLink) -> AppResult<()>;
    async fn get(&self, id: &ShareLinkId) -> AppResult<Option<ShareLink>>;
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<ShareLink>>;
    async fn update(&self, link: &ShareLink) -> AppResult<()>;
    /// Opening a link again changes nothing.
    async fn add_opening(&self, opening: &ShareLinkOpening) -> AppResult<()>;
    /// The links to `documents` that the user has opened, whether or not they are
    /// still usable, in any order.
    async fn opened_links(
        &self,
        documents: &[DocumentId],
        user: &UserId,
    ) -> AppResult<Vec<ShareLink>>;
    /// Everyone who opened a link to the document, oldest first, with the present
    /// state of each link.
    async fn openings_for_document(
        &self,
        document: &DocumentId,
    ) -> AppResult<Vec<ShareLinkOpening>>;
    /// Newest first, with the present state of each link.
    async fn openings_for_user(&self, user: &UserId) -> AppResult<Vec<ShareLinkOpening>>;
}

#[async_trait]
pub trait CommentRepository: Send + Sync {
    async fn add(&self, comment: &Comment) -> AppResult<()>;
    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Comment>>;
    /// Oldest first.
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Comment>>;
    async fn update(&self, comment: &Comment) -> AppResult<()>;
}
