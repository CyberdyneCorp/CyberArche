//! Highlights and notes on selected text (annotations spec). They are kept beside
//! the document: nothing here writes to its content or its update log.

use crate::authz::{AccessControl, Level};
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::annotations::AnnotationRepository;
use crate::ports::repositories::DocumentRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::documents::reachable;
use crate::use_cases::realtime::RealtimeUseCases;
use cyberarche_domain::annotations::{
    Anchor, Annotation, AnnotationColour, MAX_ANNOTATIONS_PER_DOCUMENT, valid_note,
};
use cyberarche_domain::ids::DocumentId;
use cyberarche_domain::memberships::Role;
use serde_json::json;
use std::sync::Arc;

pub struct AnnotationUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub annotations: Arc<dyn AnnotationRepository>,
    pub realtime: Arc<RealtimeUseCases>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

#[derive(Debug, Clone)]
pub struct NewAnnotation {
    pub anchor: Anchor,
    pub colour: AnnotationColour,
    pub note: Option<String>,
}

/// What is `None` stays as it is.
#[derive(Debug, Clone, Default)]
pub struct AnnotationChanges {
    pub anchor: Option<Anchor>,
    pub colour: Option<AnnotationColour>,
    /// `Some(None)` clears the note.
    pub note: Option<Option<String>>,
}

impl AnnotationUseCases {
    pub async fn list(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<Annotation>> {
        self.require(caller, id, Role::Viewer).await?;
        self.annotations.list_for_document(id).await
    }

    /// Requests that arrive together can exceed the limit per document by a few.
    pub async fn create(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        new: NewAnnotation,
    ) -> AppResult<Annotation> {
        self.require(caller, id, Role::Annotator).await?;
        let note = valid_note(new.note)?;
        new.anchor.validate()?;
        if self.annotations.count(id).await? >= MAX_ANNOTATIONS_PER_DOCUMENT {
            return Err(AppError::validation(&format!(
                "a document holds at most {MAX_ANNOTATIONS_PER_DOCUMENT} annotations"
            )));
        }
        let anchor = self.attach(id, new.anchor).await?;
        let now = self.clock.now();
        let annotation = Annotation {
            id: self.ids.new_id(),
            document_id: id.clone(),
            author_id: caller.user_id.clone(),
            anchor,
            colour: new.colour,
            note,
            created_at: now,
            updated_at: now,
        };
        self.annotations.add(&annotation).await?;
        self.announce(id).await;
        Ok(annotation)
    }

    /// Only for the author, while they may still annotate.
    pub async fn change(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        annotation: &str,
        changes: AnnotationChanges,
    ) -> AppResult<Annotation> {
        self.require(caller, id, Role::Annotator).await?;
        let mut annotation = self.find(id, annotation).await?;
        if annotation.author_id != caller.user_id {
            return Err(AppError::not_authorized(
                "only the author may change an annotation",
            ));
        }
        if let Some(note) = changes.note {
            annotation.note = valid_note(note)?;
        }
        if let Some(anchor) = changes.anchor {
            anchor.validate()?;
            annotation.anchor = self.attach(id, anchor).await?;
        }
        annotation.colour = changes.colour.unwrap_or(annotation.colour);
        annotation.updated_at = self.clock.now();
        self.annotations.update(&annotation).await?;
        self.announce(id).await;
        Ok(annotation)
    }

    /// The author may delete their own even when they can only read by now.
    pub async fn delete(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        annotation: &str,
    ) -> AppResult<()> {
        let level = self.require(caller, id, Role::Viewer).await?;
        let annotation = self.find(id, annotation).await?;
        if annotation.author_id != caller.user_id && !level.reaches(Role::Owner)? {
            return Err(AppError::not_authorized(
                "only the author or an owner may delete an annotation",
            ));
        }
        self.annotations.remove(id, &annotation.id).await?;
        self.announce(id).await;
        Ok(())
    }

    async fn find(&self, document: &DocumentId, id: &str) -> AppResult<Annotation> {
        let annotation = self.annotations.get(document, id).await?;
        annotation.ok_or_else(|| AppError::not_found("annotation not found"))
    }

    /// Fits the anchor to the stored text. A block without text, or that is gone,
    /// is a conflict like missing text: the client has to select again.
    async fn attach(&self, document: &DocumentId, anchor: Anchor) -> AppResult<Anchor> {
        let blocks = self.realtime.stored_blocks(document).await?;
        let block = blocks
            .iter()
            .find(|block| block["id"] == anchor.block_id.as_str());
        let text = block.and_then(|block| block["data"]["text"].as_str());
        Ok(anchor.attach(text.unwrap_or_default())?)
    }

    /// The change is already stored, so a failure here must not make the client
    /// repeat it. Clients also read the annotations when they connect.
    async fn announce(&self, document: &DocumentId) {
        let notice = json!({"type": "annotations_changed"});
        if let Err(error) = self.realtime.notify_clients(document, &notice).await {
            tracing::warn!(%error, "could not announce changed annotations");
        }
    }

    async fn require(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        role: Role,
    ) -> AppResult<Level> {
        let document = reachable(&*self.documents, &self.access, caller, id).await?;
        if document.trashed {
            return Err(AppError::not_found("document not found"));
        }
        let level = self.access.document_level(caller, &document).await?;
        level.require(role, "document")?;
        Ok(level)
    }
}
