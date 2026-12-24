//! Folders (folders spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::DocumentRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::placement::{Leaving, Placement, Target};
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::{Folder, ensure_depth, level, subtree};
use cyberarche_domain::ids::{FolderId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::placement::FolderMove;
use std::sync::Arc;

pub struct FolderUseCases {
    pub folders: Arc<dyn FolderRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub placement: Placement,
}

impl FolderUseCases {
    /// Creates a folder in a teamspace or in another folder, for those who may write
    /// there, or in the caller's private space, for any workspace member. A nested
    /// folder has the teamspace or the owner of its parent.
    pub async fn create(
        &self,
        caller: &CallerContext,
        workspace_id: &WorkspaceId,
        name: &str,
        teamspace_id: Option<TeamspaceId>,
        parent_folder_id: Option<FolderId>,
    ) -> AppResult<Folder> {
        let target = Target::folder_or_teamspace(parent_folder_id, teamspace_id.clone());
        let container = self
            .placement
            .enter(caller, workspace_id, &target, Role::Viewer)
            .await?;
        if teamspace_id.is_some() && teamspace_id.as_ref() != container.scope.teamspace() {
            return Err(AppError::validation(
                "the parent folder is not in that teamspace",
            ));
        }
        if let Some(parent) = &container.folder_id {
            let all = self
                .folders
                .list_for_workspace(&caller.tenant_id, workspace_id);
            ensure_depth(level(&all.await?, parent) + 1)?;
        }
        let folder = Folder {
            id: self.ids.new_id().into(),
            workspace_id: workspace_id.clone(),
            tenant_id: caller.tenant_id.clone(),
            name: name.to_owned(),
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            teamspace_id: None,
            parent_folder_id: None,
            owner_id: caller.user_id.clone(),
        }
        .create()?
        .placed(&container);
        self.folders.add(&folder).await?;
        Ok(folder)
    }

    /// Moves a folder with everything inside it, under the rules for documents.
    pub async fn place(
        &self,
        caller: &CallerContext,
        id: &FolderId,
        target: &Target,
    ) -> AppResult<Folder> {
        let (folder, role) = self.placement.visible_folder(caller, id).await?;
        let to = self
            .placement
            .enter(caller, &folder.workspace_id, target, Role::Viewer)
            .await?;
        let item = Leaving {
            workspace: &folder.workspace_id,
            from: &folder.container(),
            role: Some(role),
        };
        self.placement.require_leave(caller, item, &to).await?;
        self.folders.relocate(&FolderMove { folder, to }).await
    }

    /// The folders that the caller can access: those of their teamspaces, their own
    /// private ones and those shared with them.
    pub async fn list_for_workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Folder>> {
        let folders = self
            .folders
            .list_for_workspace(&caller.tenant_id, workspace);
        self.access.visible_folders(caller, folders.await?).await
    }

    /// The folder and what the caller may do with it.
    pub async fn get_with_role(
        &self,
        caller: &CallerContext,
        id: &FolderId,
    ) -> AppResult<(Folder, Role)> {
        self.placement.visible_folder(caller, id).await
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
    /// keep their teamspace or owner, so restoring one returns it there. Whoever only
    /// has a share of the folder may not delete it.
    pub async fn delete(&self, caller: &CallerContext, id: &FolderId) -> AppResult<()> {
        let (root, role) = self.placement.visible_folder(caller, id).await?;
        let item = Leaving {
            workspace: &root.workspace_id,
            from: &root.container(),
            role: Some(role),
        };
        self.placement.require_removal(caller, item).await?;
        let tenant = &caller.tenant_id;
        let all = self.folders.list_for_workspace(tenant, &root.workspace_id);
        let all = all.await?;
        let now = self.clock.now();
        for (folder, _) in subtree(&all, id) {
            for document in self.documents.list_for_folder(tenant, &folder.id).await? {
                let trashed = Document {
                    folder_id: None,
                    ..document.trash(now)
                };
                self.documents.update(&trashed).await?;
            }
        }
        self.folders.delete(tenant, id).await
    }

    /// The folders directly inside one that the caller may view.
    pub async fn children(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Vec<Folder>> {
        let (parent, _) = self.placement.visible_folder(caller, id).await?;
        let mut folders = self
            .folders
            .list_for_workspace(&caller.tenant_id, &parent.workspace_id)
            .await?;
        folders.retain(|folder| folder.parent_folder_id.as_ref() == Some(id));
        self.access.visible_folders(caller, folders).await
    }

    async fn editable(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Folder> {
        let (folder, role) = self.placement.visible_folder(caller, id).await?;
        if role < Role::Editor {
            return Err(AppError::not_authorized("requires edit on the folder"));
        }
        Ok(folder)
    }
}
