//! Highlights and notes on selected text (annotations spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list, reply};
use crate::lax;
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, patch};
use cyberarche_application::use_cases::annotations::{AnnotationChanges, NewAnnotation};
use cyberarche_domain::annotations::{Anchor, Annotation, AnnotationColour};
use cyberarche_domain::ids::{DocumentId, UserId};
use serde::Deserialize;

pub fn routes() -> Router<ApiState> {
    let annotations = Router::new()
        .route("/", get(list_annotations).post(create_annotation))
        .route(
            "/{annotation_id}",
            patch(change_annotation).delete(delete_annotation),
        );
    Router::new().nest("/api/v1/documents/{document_id}/annotations", annotations)
}

response!(AnnotationResponse from Annotation {
    id: String,
    document_id: DocumentId,
    author_id: UserId,
    anchor: Anchor,
    colour: AnnotationColour,
    note: Option<String>,
    created_at: Time,
    updated_at: Time,
});

#[derive(Deserialize)]
struct CreateAnnotationRequest {
    anchor: Anchor,
    colour: AnnotationColour,
    note: Option<String>,
}

/// What is left out stays as it is. For `note`, null removes it.
#[derive(Deserialize)]
struct ChangeAnnotationRequest {
    anchor: Option<Anchor>,
    colour: Option<AnnotationColour>,
    #[serde(default, deserialize_with = "lax::given")]
    note: Option<Option<String>>,
}

async fn list_annotations(
    session: Session,
    Path(id): Path<DocumentId>,
) -> Reply<Vec<AnnotationResponse>> {
    let annotations = &session.cases.annotations;
    list(annotations.list(&session.caller, &id).await?)
}

async fn create_annotation(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<CreateAnnotationRequest>,
) -> Created<AnnotationResponse> {
    let new = NewAnnotation {
        anchor: body.anchor,
        colour: body.colour,
        note: body.note,
    };
    let annotations = &session.cases.annotations;
    created(annotations.create(&session.caller, &id, new).await?)
}

async fn change_annotation(
    session: Session,
    Path((id, annotation)): Path<(DocumentId, String)>,
    Body(body): Body<ChangeAnnotationRequest>,
) -> Reply<AnnotationResponse> {
    let changes = AnnotationChanges {
        anchor: body.anchor,
        colour: body.colour,
        note: body.note,
    };
    let annotations = &session.cases.annotations;
    let changed = annotations.change(&session.caller, &id, &annotation, changes);
    reply(changed.await?)
}

async fn delete_annotation(
    session: Session,
    Path((id, annotation)): Path<(DocumentId, String)>,
) -> Done {
    let annotations = &session.cases.annotations;
    annotations
        .delete(&session.caller, &id, &annotation)
        .await?;
    done()
}
