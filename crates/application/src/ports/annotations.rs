use crate::error::AppResult;
use async_trait::async_trait;
use cyberarche_domain::annotations::Annotation;
use cyberarche_domain::ids::DocumentId;

#[async_trait]
pub trait AnnotationRepository: Send + Sync {
    async fn add(&self, annotation: &Annotation) -> AppResult<()>;
    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Annotation>>;
    /// Oldest first.
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Annotation>>;
    async fn count(&self, document: &DocumentId) -> AppResult<usize>;
    /// Stores a changed anchor, colour and note. One deleted meanwhile stays away.
    async fn update(&self, annotation: &Annotation) -> AppResult<()>;
    async fn remove(&self, document: &DocumentId, id: &str) -> AppResult<()>;
}
