use super::table::Table;
use crate::error::AppResult;
use crate::ports::annotations::AnnotationRepository;
use async_trait::async_trait;
use cyberarche_domain::annotations::Annotation;
use cyberarche_domain::ids::DocumentId;

#[derive(Debug, Default)]
pub struct MemoryAnnotations(Table<String, Annotation>);

#[async_trait]
impl AnnotationRepository for MemoryAnnotations {
    async fn add(&self, annotation: &Annotation) -> AppResult<()> {
        self.0.put(annotation.id.clone(), annotation.clone());
        Ok(())
    }

    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Annotation>> {
        let annotation = self.0.get(&id.to_owned());
        Ok(annotation.filter(|annotation| annotation.document_id == *document))
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Annotation>> {
        let mut annotations = self.0.select(|found| found.document_id == *document);
        annotations.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        Ok(annotations)
    }

    async fn count(&self, document: &DocumentId) -> AppResult<usize> {
        Ok(self.0.select(|found| found.document_id == *document).len())
    }

    async fn update(&self, annotation: &Annotation) -> AppResult<()> {
        self.0.update_where(
            |stored| stored.id == annotation.id,
            |stored| *stored = annotation.clone(),
        );
        Ok(())
    }

    async fn remove(&self, document: &DocumentId, id: &str) -> AppResult<()> {
        self.0
            .retain(|stored| stored.id != id || stored.document_id != *document);
        Ok(())
    }
}
