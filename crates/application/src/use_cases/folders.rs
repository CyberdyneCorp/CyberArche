//! Folders (folders spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::DocumentRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use std::sync::Arc;

pub struct FolderUseCases {
    pub folders: Arc<dyn FolderRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl FolderUseCases {
    /// Creates a folder in a teamspace (editors) or in the caller's private space
    /// (any workspace member). A nested folder takes its parent's teamspace.
    pub async fn create(
        &self,
        caller: &CallerContext,
        workspace_id: &WorkspaceId,
        name: &str,
        teamspace_id: Option<TeamspaceId>,
        parent_folder_id: Option<FolderId>,
    ) -> AppResult<Folder> {
        match &teamspace_id {
            Some(teamspace) => {
                if !self
                    .can_edit_teamspace(caller, workspace_id, teamspace)
                    .await?
                {
                    return Err(AppError::not_authorized("requires editor on the teamspace"));
                }
            }
            None => {
                self.access
                    .require_workspace(caller, workspace_id, Role::Viewer)
                    .await?;
            }
        }
        let teamspace_id = match &parent_folder_id {
            Some(parent) => self.visible(caller, parent).await?.teamspace_id,
            None => teamspace_id,
        };
        let folder = Folder {
            id: self.ids.new_id().into(),
            workspace_id: workspace_id.clone(),
            tenant_id: caller.tenant_id.clone(),
            name: name.to_owned(),
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            teamspace_id,
            parent_folder_id,
        }
        .create()?;
        self.folders.add(&folder).await?;
        Ok(folder)
    }

    /// Teamspace folders the caller can access, plus their own private ones.
    pub async fn list_for_workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Folder>> {
        let mut visible = Vec::new();
        for folder in self
            .folders
            .list_for_workspace(&caller.tenant_id, workspace)
            .await?
        {
            if self.can_see(caller, &folder).await? {
                visible.push(folder);
            }
        }
        Ok(visible)
    }

    pub async fn rename(
        &self,
        caller: &CallerContext,
        id: &FolderId,
        name: &str,
    ) -> AppResult<Folder> {
        let renamed = self.editable(caller, id).await?.rename(name)?;
        self.folders.update(&renamed).await?;
        Ok(renamed)
    }

    /// Deletes a folder and its sub-folders. Their documents go to the trash and
    /// keep their teamspace, so restoring one returns it there.
    pub async fn delete(&self, caller: &CallerContext, id: &FolderId) -> AppResult<()> {
        let root = self.editable(caller, id).await?;
        let updated_at = self.clock.now();
        for folder in self.subtree(caller, root).await? {
            for document in self
                .documents
                .list_for_folder(&caller.tenant_id, &folder)
                .await?
            {
                let trashed = Document {
                    trashed: true,
                    folder_id: None,
                    updated_at,
                    ..document
                };
                self.documents.update(&trashed).await?;
            }
        }
        self.folders.delete(&caller.tenant_id, id).await
    }

    pub async fn children(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Vec<Folder>> {
        let parent = self.visible(caller, id).await?;
        let mut folders = self
            .folders
            .list_for_workspace(&caller.tenant_id, &parent.workspace_id)
            .await?;
        folders.retain(|folder| folder.parent_folder_id.as_ref() == Some(id));
        Ok(folders)
    }

    async fn subtree(&self, caller: &CallerContext, root: Folder) -> AppResult<Vec<FolderId>> {
        let all = self
            .folders
            .list_for_workspace(&caller.tenant_id, &root.workspace_id)
            .await?;
        let mut ids = vec![root.id];
        let mut at = 0;
        while at < ids.len() {
            let inside = |folder: &&Folder| {
                folder.parent_folder_id.as_ref() == Some(&ids[at]) && !ids.contains(&folder.id)
            };
            let found: Vec<FolderId> = all
                .iter()
                .filter(inside)
                .map(|folder| folder.id.clone())
                .collect();
            ids.extend(found);
            at += 1;
        }
        Ok(ids)
    }

    async fn can_edit_teamspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<bool> {
        let role = self
            .access
            .inherited_role(caller, workspace, teamspace)
            .await?;
        Ok(role >= Some(Role::Editor))
    }

    /// A folder the caller cannot see is reported as missing.
    async fn visible(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Folder> {
        if let Some(folder) = self.folders.get(&caller.tenant_id, id).await?
            && self.can_see(caller, &folder).await?
        {
            return Ok(folder);
        }
        Err(AppError::not_found("folder not found"))
    }

    async fn editable(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Folder> {
        let folder = self.visible(caller, id).await?;
        let allowed = match &folder.teamspace_id {
            Some(teamspace) => {
                self.can_edit_teamspace(caller, &folder.workspace_id, teamspace)
                    .await?
            }
            None => folder.created_by == caller.user_id,
        };
        if allowed {
            Ok(folder)
        } else {
            Err(AppError::not_authorized("requires edit on the folder"))
        }
    }

    async fn can_see(&self, caller: &CallerContext, folder: &Folder) -> AppResult<bool> {
        let Some(teamspace) = &folder.teamspace_id else {
            return Ok(folder.created_by == caller.user_id);
        };
        let role = self
            .access
            .inherited_role(caller, &folder.workspace_id, teamspace)
            .await?;
        Ok(role.is_some())
    }
}
