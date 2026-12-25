//! Page templates (templates spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::ports::templates::TemplateRepository;
use crate::use_cases::documents::{CreateDocument, DocumentUseCases};
use crate::use_cases::realtime::RealtimeUseCases;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, TeamspaceId, TemplateId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::templates::Template;
use serde_json::Value;
use std::sync::Arc;

pub struct TemplateUseCases {
    pub templates: Arc<dyn TemplateRepository>,
    pub documents: Arc<DocumentUseCases>,
    pub realtime: Arc<RealtimeUseCases>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

/// Gives a block and its children new ids, so documents never share block ids.
fn with_fresh_ids(mut block: Value, ids: &dyn IdGenerator) -> Value {
    if let Some(fields) = block.as_object_mut() {
        fields.insert("id".to_owned(), ids.new_id().into());
        if let Some(Value::Array(children)) = fields.get_mut("children") {
            for child in children {
                *child = with_fresh_ids(child.take(), ids);
            }
        }
    }
    block
}

impl TemplateUseCases {
    pub async fn save_from_document(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        name: &str,
        document: &DocumentId,
    ) -> AppResult<Template> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let content = self.realtime.read_blocks(caller, document).await?;
        let name = match name.trim() {
            "" => "Untitled template",
            name => name,
        };
        let template = Template {
            id: self.ids.new_id().into(),
            tenant_id: caller.tenant_id.clone(),
            workspace_id: workspace.clone(),
            name: name.to_owned(),
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            content,
        };
        self.templates.add(&template).await?;
        Ok(template)
    }

    pub async fn list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Template>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.templates
            .list_for_workspace(&caller.tenant_id, workspace)
            .await
    }

    /// Creates a document with a copy of the template's blocks. An empty title
    /// means the template's name.
    pub async fn instantiate(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &TemplateId,
        title: &str,
        teamspace_id: Option<TeamspaceId>,
    ) -> AppResult<Document> {
        let template = self.template(caller, id).await?;
        if template.workspace_id != *workspace {
            return Err(AppError::not_found("template not found"));
        }
        let title = if title.is_empty() {
            template.name
        } else {
            title.to_owned()
        };
        let workspace_id = workspace.clone();
        let new = CreateDocument {
            workspace_id,
            title,
            parent_id: None,
            teamspace_id,
            folder_id: None,
        };
        let document = self.documents.create(caller, new).await?;
        if !template.content.is_empty() {
            let copy = |block| with_fresh_ids(block, &*self.ids);
            let blocks: Vec<Value> = template.content.into_iter().map(copy).collect();
            let update = self.realtime.engine.append_blocks(&[], &blocks)?;
            let origin = format!("template:{}", caller.user_id);
            self.realtime
                .apply(caller, &document.id, &update, Some(&origin))
                .await?;
        }
        Ok(document)
    }

    /// Only the creator or a workspace owner may delete a template.
    pub async fn delete(&self, caller: &CallerContext, id: &TemplateId) -> AppResult<()> {
        let template = self.template(caller, id).await?;
        let role = self
            .access
            .workspace_role(caller, &template.workspace_id)
            .await?;
        if template.created_by != caller.user_id && role != Some(Role::Owner) {
            return Err(AppError::not_authorized(
                "only the creator or an owner may delete this",
            ));
        }
        self.templates.delete(&caller.tenant_id, id).await
    }

    async fn template(&self, caller: &CallerContext, id: &TemplateId) -> AppResult<Template> {
        let template = self.templates.get(&caller.tenant_id, id).await?;
        template.ok_or_else(|| AppError::not_found("template not found"))
    }
}
