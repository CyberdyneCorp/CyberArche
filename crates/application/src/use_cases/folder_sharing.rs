//! Sharing folders (permissions-sharing spec). A grant covers the folder and all
//! that is inside it at any depth, now or later: access is read from the folders
//! above an item, and nothing is copied to the items.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::telemetry::Clock;
use crate::use_cases::org_directory::OrgDirectoryUseCases;
use crate::use_cases::placement::Placement;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, UserId};
use cyberarche_domain::memberships::{FolderGrant, Role};
use std::sync::Arc;

pub struct FolderSharingUseCases {
    pub folders: Arc<dyn FolderRepository>,
    pub placement: Placement,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub org_directory: OrgDirectoryUseCases,
}

impl FolderSharingUseCases {
    /// Gives a user a role on a folder, or changes it. It adds to what they have
    /// otherwise and never lowers it.
    pub async fn grant(
        &self,
        caller: &CallerContext,
        id: &FolderId,
        user_id: UserId,
        role: Role,
    ) -> AppResult<FolderGrant> {
        let folder = self.owned(caller, id).await?;
        if user_id == caller.user_id && role != Role::Owner {
            return Err(AppError::validation(
                "you cannot lower your own role; another owner can",
            ));
        }
        let current = self.folders.grant(id, &user_id).await?;
        let current = current.map(|grant| grant.role);
        self.org_directory
            .require_colleague(caller, &user_id, current, role)
            .await?;
        let grant = FolderGrant {
            folder_id: folder.id.clone(),
            user_id,
            role,
            granted_by: caller.user_id.clone(),
            granted_at: self.clock.now(),
        };
        self.folders.add_grant(&grant).await?;
        self.access.changed(&folder.workspace_id, &folder.id).await;
        Ok(grant)
    }

    pub async fn list_grants(
        &self,
        caller: &CallerContext,
        id: &FolderId,
    ) -> AppResult<Vec<FolderGrant>> {
        let folder = self.owned(caller, id).await?;
        self.folders.list_grants(&[folder.id]).await
    }

    /// The user keeps what they have in other ways.
    pub async fn remove_grant(
        &self,
        caller: &CallerContext,
        id: &FolderId,
        user: &UserId,
    ) -> AppResult<()> {
        let folder = self.owned(caller, id).await?;
        if !self.folders.remove_grant(id, user).await? {
            return Err(AppError::not_found("grant not found"));
        }
        self.access.changed(&folder.workspace_id, &folder.id).await;
        Ok(())
    }

    /// The folders that the caller reaches only through a grant, with their role, the
    /// latest first. Folders inside a listed one are left out.
    pub async fn list_shared_with_me(
        &self,
        caller: &CallerContext,
    ) -> AppResult<Vec<(Folder, Role)>> {
        let grants = self.folders.grants_for_user(&caller.user_id).await?;
        let ids: Vec<_> = grants.into_iter().map(|grant| grant.folder_id).collect();
        let above = self.access.folders_above(caller, &ids).await?;
        let granted = ids.iter().filter_map(|id| above.chain(Some(id)).next());
        let granted: Vec<_> = granted.map(|granted| &granted.folder).collect();
        let spaces = self
            .access
            .space_roles(caller, granted.iter().copied())
            .await?;
        let is_reached_otherwise = |folder: &Folder| {
            let container = folder.parent_folder_id.as_ref();
            spaces.place(caller, folder).role().is_some() || above.role(container).is_some()
        };
        let shared = granted
            .into_iter()
            .filter(|folder| !is_reached_otherwise(folder));
        self.access
            .visible_folders(caller, shared.cloned().collect())
            .await
    }

    async fn owned(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Folder> {
        let (folder, role) = self.placement.visible_folder(caller, id).await?;
        if role < Role::Owner {
            return Err(AppError::not_authorized("requires owner on the folder"));
        }
        Ok(folder)
    }
}
