//! Documents saved as a starting point for others (templates spec).

use crate::ApiState;
use crate::dto::{DocumentResponse, Time};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list, optional_id};
use axum::Router;
use axum::extract::Path;
use axum::routing::{delete, get, post};
use cyberarche_domain::ids::{DocumentId, TemplateId, UserId, WorkspaceId};
use cyberarche_domain::templates::Template;
use serde::{Deserialize, Serialize};

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/templates";
    Router::new()
        .route(base, get(list_templates).post(save))
        .route(
            &format!("{base}/{{template_id}}/instantiate"),
            post(instantiate),
        )
        .route("/api/v1/templates/{template_id}", delete(remove))
}

#[derive(Serialize)]
struct TemplateResponse {
    id: TemplateId,
    name: String,
    created_by: UserId,
    created_at: Time,
    block_count: usize,
}

impl From<Template> for TemplateResponse {
    fn from(template: Template) -> Self {
        Self {
            id: template.id,
            name: template.name,
            created_by: template.created_by,
            created_at: template.created_at.into(),
            block_count: template.content.len(),
        }
    }
}

#[derive(Deserialize)]
struct SaveRequest {
    name: String,
    document_id: DocumentId,
}

async fn save(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<SaveRequest>,
) -> Created<TemplateResponse> {
    let templates = &session.cases.templates;
    let saved = templates.save_from_document(&session.caller, &id, &body.name, &body.document_id);
    created(saved.await?)
}

async fn list_templates(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<TemplateResponse>> {
    list(session.cases.templates.list(&session.caller, &id).await?)
}

#[derive(Deserialize)]
struct InstantiateRequest {
    #[serde(default)]
    title: String,
    teamspace_id: Option<String>,
}

async fn instantiate(
    session: Session,
    Path((id, template)): Path<(WorkspaceId, TemplateId)>,
    Body(body): Body<InstantiateRequest>,
) -> Created<DocumentResponse> {
    let teamspace = optional_id(body.teamspace_id);
    let templates = &session.cases.templates;
    let document = templates.instantiate(&session.caller, &id, &template, &body.title, teamspace);
    created(document.await?)
}

async fn remove(session: Session, Path(id): Path<TemplateId>) -> Done {
    session.cases.templates.delete(&session.caller, &id).await?;
    done()
}
