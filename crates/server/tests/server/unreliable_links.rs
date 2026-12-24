//! Share links that can stop answering, which leaves the access of a user who has
//! no stronger role unknown.

use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::sharing::ShareLinkRepository;
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId};
use cyberarche_domain::sharing::{ShareLink, ShareLinkOpening};
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Working,
    Failing,
    Hanging,
}

pub struct UnreliableLinks {
    pub stored: Arc<dyn ShareLinkRepository>,
    pub mode: watch::Receiver<Mode>,
}

#[async_trait]
impl ShareLinkRepository for UnreliableLinks {
    async fn add(&self, link: &ShareLink) -> AppResult<()> {
        self.stored.add(link).await
    }

    async fn get(&self, id: &ShareLinkId) -> AppResult<Option<ShareLink>> {
        self.stored.get(id).await
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<ShareLink>> {
        self.stored.list_for_document(document).await
    }

    async fn update(&self, link: &ShareLink) -> AppResult<()> {
        self.stored.update(link).await
    }

    async fn add_opening(&self, opening: &ShareLinkOpening) -> AppResult<()> {
        self.stored.add_opening(opening).await
    }

    async fn opened_links(
        &self,
        documents: &[DocumentId],
        user: &UserId,
    ) -> AppResult<Vec<ShareLink>> {
        let mode = *self.mode.borrow();
        match mode {
            Mode::Working => self.stored.opened_links(documents, user).await,
            Mode::Failing => Err(anyhow::anyhow!("db down").into()),
            Mode::Hanging => std::future::pending().await,
        }
    }

    async fn openings_for_document(
        &self,
        document: &DocumentId,
    ) -> AppResult<Vec<ShareLinkOpening>> {
        self.stored.openings_for_document(document).await
    }

    async fn openings_for_user(&self, user: &UserId) -> AppResult<Vec<ShareLinkOpening>> {
        self.stored.openings_for_user(user).await
    }
}
