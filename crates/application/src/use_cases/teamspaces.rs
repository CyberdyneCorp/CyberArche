//! Teamspaces and favorites (teamspaces and favorites specs).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::DocumentRepository;
use crate::ports::teamspaces::{FavoriteRepository, TeamspaceRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::documents::in_order;
use crate::use_cases::org_directory::OrgDirectoryUseCases;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use std::sync::Arc;

pub struct TeamspaceUseCases {
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub org_directory: OrgDirectoryUseCases,
}

impl TeamspaceUseCases {
    /// Creates a teamspace owned by the caller. An empty icon gets the default.
    pub async fn create(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        name: &str,
        icon: &str,
    ) -> AppResult<Teamspace> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let now = self.clock.now();
        let teamspace = Teamspace {
            id: self.ids.new_id().into(),
            workspace_id: workspace.clone(),
            tenant_id: caller.tenant_id.clone(),
            name: name.to_owned(),
            icon: icon.to_owned(),
            created_by: caller.user_id.clone(),
            created_at: now,
        }
        .create()?;
        self.teamspaces.add(&teamspace).await?;
        self.teamspaces
            .add_member(&TeamspaceMembership {
                teamspace_id: teamspace.id.clone(),
                user_id: caller.user_id.clone(),
                role: Role::Owner,
                granted_at: now,
            })
            .await?;
        self.access.created(&teamspace.id).await;
        Ok(teamspace)
    }

    /// Workspace members see every teamspace; others only those they belong to.
    pub async fn list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Teamspace>> {
        if self
            .access
            .workspace_role(caller, workspace)
            .await?
            .is_some()
        {
            return self
                .teamspaces
                .list_for_workspace(&caller.tenant_id, workspace)
                .await;
        }
        self.teamspaces
            .teamspaces_for_user(&caller.tenant_id, workspace, &caller.user_id)
            .await
    }

    pub async fn get(&self, caller: &CallerContext, id: &TeamspaceId) -> AppResult<Teamspace> {
        self.with_role(caller, id, Role::Viewer).await
    }

    pub async fn add_member(
        &self,
        caller: &CallerContext,
        id: &TeamspaceId,
        user_id: UserId,
        role: Role,
    ) -> AppResult<TeamspaceMembership> {
        let teamspace = self.owned(caller, id).await?;
        let members = self.teamspaces.members(id).await?;
        let current = members.iter().find(|member| member.user_id == user_id);
        let current = current.map(|member| member.role);
        self.org_directory
            .require_colleague(caller, &user_id, current, role)
            .await?;
        let granted_at = self.clock.now();
        let membership = TeamspaceMembership {
            teamspace_id: teamspace.id.clone(),
            user_id,
            role,
            granted_at,
        };
        self.teamspaces.add_member(&membership).await?;
        self.access
            .changed(&teamspace.workspace_id, &teamspace.id)
            .await;
        Ok(membership)
    }

    pub async fn remove_member(
        &self,
        caller: &CallerContext,
        id: &TeamspaceId,
        user: &UserId,
    ) -> AppResult<()> {
        let teamspace = self.owned(caller, id).await?;
        self.teamspaces.remove_member(id, user).await?;
        self.access.changed(&teamspace.workspace_id, id).await;
        Ok(())
    }

    pub async fn members(
        &self,
        caller: &CallerContext,
        id: &TeamspaceId,
    ) -> AppResult<Vec<TeamspaceMembership>> {
        self.with_role(caller, id, Role::Viewer).await?;
        self.teamspaces.members(id).await
    }

    /// Deletes a teamspace and its folders. Its documents go to the trash,
    /// detached, so they survive without pointing at something that is gone.
    pub async fn delete(&self, caller: &CallerContext, id: &TeamspaceId) -> AppResult<()> {
        let teamspace = self.owned(caller, id).await?;
        let tenant = &caller.tenant_id;
        let folders = self.folders.list_for_teamspace(tenant, id).await?;
        let reached = self
            .access
            .reached_with(&teamspace.workspace_id, id, &folders)
            .await?;
        let now = self.clock.now();
        self.documents.trash_teamspace(&teamspace, now).await?;
        for folder in &folders {
            self.folders.delete(tenant, &folder.id).await?;
        }
        self.teamspaces.delete(tenant, id).await?;
        self.access.ended(id, reached).await;
        Ok(())
    }

    pub async fn documents(
        &self,
        caller: &CallerContext,
        id: &TeamspaceId,
    ) -> AppResult<Vec<Document>> {
        self.with_role(caller, id, Role::Viewer).await?;
        self.documents
            .list_for_teamspace(&caller.tenant_id, id)
            .await
    }

    /// For changing who has access.
    async fn owned(&self, caller: &CallerContext, id: &TeamspaceId) -> AppResult<Teamspace> {
        let teamspace = self.stored(caller, id).await?;
        self.access
            .current()
            .require_teamspace(caller, &teamspace, Role::Owner)
            .await?;
        Ok(teamspace)
    }

    async fn with_role(
        &self,
        caller: &CallerContext,
        id: &TeamspaceId,
        role: Role,
    ) -> AppResult<Teamspace> {
        let teamspace = self.stored(caller, id).await?;
        self.access
            .require_teamspace(caller, &teamspace, role)
            .await?;
        Ok(teamspace)
    }

    async fn stored(&self, caller: &CallerContext, id: &TeamspaceId) -> AppResult<Teamspace> {
        let teamspace = self.teamspaces.get(&caller.tenant_id, id).await?;
        teamspace.ok_or_else(|| AppError::not_found("teamspace not found"))
    }
}

pub struct FavoriteUseCases {
    pub favorites: Arc<dyn FavoriteRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub access: AccessControl,
}

impl FavoriteUseCases {
    pub async fn add(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<()> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        let document = document
            .filter(|document| !document.trashed)
            .ok_or_else(|| AppError::not_found("document not found"))?;
        self.access
            .require_document(caller, &document, Role::Viewer)
            .await?;
        self.favorites.add(&caller.user_id, id).await
    }

    pub async fn remove(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<()> {
        self.favorites.remove(&caller.user_id, id).await
    }

    /// The caller's favorites that they can still see.
    pub async fn list(&self, caller: &CallerContext) -> AppResult<Vec<Document>> {
        let ids = self.favorites.list_for_user(&caller.user_id).await?;
        let found = self.documents.get_many(&caller.tenant_id, &ids).await?;
        let mut documents = in_order(&ids, found);
        documents.retain(|document| !document.trashed);
        self.access.visible(caller, documents).await
    }
}
