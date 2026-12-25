use super::table::Table;
use crate::error::AppResult;
use crate::ports::sharing::{CommentRepository, ShareLinkRepository};
use async_trait::async_trait;
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId};
use cyberarche_domain::sharing::{Comment, ShareLink, ShareLinkOpening};
use std::cmp::Reverse;

#[derive(Debug, Default)]
pub struct MemoryShareLinks {
    links: Table<ShareLinkId, ShareLink>,
    openings: Table<(ShareLinkId, UserId), ShareLinkOpening>,
}

impl MemoryShareLinks {
    /// Openings with the present state of their links.
    fn opened(&self, matches: impl Fn(&ShareLinkOpening) -> bool) -> Vec<ShareLinkOpening> {
        let openings = self.openings.select(matches).into_iter();
        openings
            .filter_map(|opening| {
                let link = self.links.get(&opening.link.id)?;
                Some(ShareLinkOpening { link, ..opening })
            })
            .collect()
    }
}

#[async_trait]
impl ShareLinkRepository for MemoryShareLinks {
    async fn add(&self, link: &ShareLink) -> AppResult<()> {
        self.update(link).await
    }

    async fn get(&self, id: &ShareLinkId) -> AppResult<Option<ShareLink>> {
        Ok(self.links.get(id))
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<ShareLink>> {
        Ok(self.links.select(|link| link.document_id == *document))
    }

    async fn update(&self, link: &ShareLink) -> AppResult<()> {
        self.links.put(link.id.clone(), link.clone());
        Ok(())
    }

    async fn add_opening(&self, opening: &ShareLinkOpening) -> AppResult<()> {
        let key = (opening.link.id.clone(), opening.user_id.clone());
        if self.openings.get(&key).is_none() {
            self.openings.put(key, opening.clone());
        }
        Ok(())
    }

    async fn opened_links(
        &self,
        documents: &[DocumentId],
        user: &UserId,
    ) -> AppResult<Vec<ShareLink>> {
        let openings = self.opened(|opening| {
            documents.contains(&opening.link.document_id) && opening.user_id == *user
        });
        Ok(openings.into_iter().map(|opening| opening.link).collect())
    }

    async fn openings_for_document(
        &self,
        document: &DocumentId,
    ) -> AppResult<Vec<ShareLinkOpening>> {
        let mut openings = self.opened(|opening| opening.link.document_id == *document);
        openings.sort_by_key(|opening| (opening.opened_at, opening.user_id.clone()));
        Ok(openings)
    }

    async fn openings_for_user(&self, user: &UserId) -> AppResult<Vec<ShareLinkOpening>> {
        let mut openings = self.opened(|opening| opening.user_id == *user);
        openings.sort_by_key(|opening| Reverse(opening.opened_at));
        Ok(openings)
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
