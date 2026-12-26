//! Workspaces (document-model spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::rag::Rag;
use crate::ports::repositories::{MembershipRepository, WorkspaceRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use cyberarche_domain::workspaces::Workspace;
use std::sync::Arc;

pub fn project_slug_for(workspace: &Workspace) -> String {
    format!("ws-{}", workspace.id)
}

pub struct WorkspaceUseCases {
    pub workspaces: Arc<dyn WorkspaceRepository>,
    pub memberships: Arc<dyn MembershipRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub rag: Option<Arc<dyn Rag>>,
}

impl WorkspaceUseCases {
    /// Creates a workspace in the caller's tenant, owned by the caller.
    pub async fn create(&self, caller: &CallerContext, name: &str) -> AppResult<Workspace> {
        let now = self.clock.now();
        let workspace = Workspace::create(
            self.ids.new_id().into(),
            caller.tenant_id.clone(),
            name,
            caller.user_id.clone(),
            now,
        )?;
        let workspace = self.provision_rag(workspace).await;
        self.workspaces.add(&workspace).await?;
        self.memberships
            .add_workspace_member(&WorkspaceMembership {
                workspace_id: workspace.id.clone(),
                user_id: caller.user_id.clone(),
                role: Role::Owner,
                granted_at: now,
            })
            .await?;
        self.access.changed(&workspace.id, &workspace.id).await;
        Ok(workspace)
    }

    pub async fn list(&self, caller: &CallerContext) -> AppResult<Vec<Workspace>> {
        self.workspaces.list_for_tenant(&caller.tenant_id).await
    }

    pub async fn get(&self, caller: &CallerContext, id: &WorkspaceId) -> AppResult<Workspace> {
        let workspace = self.workspaces.get(&caller.tenant_id, id).await?;
        workspace.ok_or_else(|| AppError::not_found("workspace not found"))
    }

    /// A provider outage must not block creation. The project is then created on
    /// first knowledge use.
    async fn provision_rag(&self, workspace: Workspace) -> Workspace {
        let Some(rag) = &self.rag else {
            return workspace;
        };
        let slug = project_slug_for(&workspace);
        match rag.ensure_project(&slug, &workspace.name).await {
            Ok(()) => workspace.with_rag_project(&slug),
            Err(error) => {
                tracing::warn!(workspace = %workspace.id, %error, "RAG project provisioning deferred");
                workspace
            }
        }
    }
}
