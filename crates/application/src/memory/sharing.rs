use super::table::Table;
use crate::error::AppResult;
use crate::ports::sharing::{CommentRepository, ShareLinkRepository};
use async_trait::async_trait;
use cyberarche_domain::ids::{DocumentId, ShareLinkId};
use cyberarche_domain::sharing::{Comment, ShareLink};

#[derive(Debug, Default)]
pub struct MemoryShareLinks(Table<ShareLinkId, ShareLink>);

#[async_trait]
impl ShareLinkRepository for MemoryShareLinks {
    async fn add(&self, link: &ShareLink) -> AppResult<()> {
        self.update(link).await
    }

    async fn get(&self, id: &ShareLinkId) -> AppResult<Option<ShareLink>> {
        Ok(self.0.get(id))
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<ShareLink>> {
        Ok(self.0.select(|link| link.document_id == *document))
    }

    async fn update(&self, link: &ShareLink) -> AppResult<()> {
        self.0.put(link.id.clone(), link.clone());
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryComments(Table<String, Comment>);

#[async_trait]
impl CommentRepository for MemoryComments {
    async fn add(&self, comment: &Comment) -> AppResult<()> {
        self.update(comment).await
    }

    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Comment>> {
        let comment = self.0.get(&id.to_owned());
        Ok(comment.filter(|comment| comment.document_id == *document))
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Comment>> {
        let mut comments = self.0.select(|comment| comment.document_id == *document);
        comments.sort_by_key(|comment| comment.created_at);
        Ok(comments)
    }

    async fn update(&self, comment: &Comment) -> AppResult<()> {
        self.0.put(comment.id.clone(), comment.clone());
        Ok(())
    }
}
