//! Who may put documents and folders where (document-model and folders specs). The
//! only place with these rules: creating, filing and moving all ask here.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::DocumentRepository;
use crate::ports::teamspaces::TeamspaceRepository;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::{Place, Role};
use cyberarche_domain::placement::{Container, Scope};
use std::sync::Arc;

/// Where an item is to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The caller's own space, outside any teamspace and folder.
    PrivateSpace,
    /// Directly in a teamspace.
    Teamspace(TeamspaceId),
    Folder(FolderId),
    /// Next to a document that becomes the parent.
    Below(DocumentId),
}

impl Target {
    pub fn folder_or_teamspace(folder: Option<FolderId>, teamspace: Option<TeamspaceId>) -> Self {
        let teamspace = teamspace.map(Self::Teamspace);
        let folder = folder.map(Self::Folder);
        folder.or(teamspace).unwrap_or(Self::PrivateSpace)
    }
}

/// An item to move, with what the caller has on it.
pub struct Leaving<'a> {
    pub workspace: &'a WorkspaceId,
    pub from: &'a Container,
    pub role: Option<Role>,
}

#[derive(Clone)]
pub struct Placement {
    pub documents: Arc<dyn DocumentRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub access: AccessControl,
}

impl Placement {
    /// The container of a target in which the caller may write. A target that they
    /// cannot see is reported as missing. For their private space they need the
    /// role `member` in the workspace.
    pub async fn enter(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        target: &Target,
        member: Role,
    ) -> AppResult<Container> {
        match target {
            Target::PrivateSpace => {
                self.access
                    .require_workspace(caller, workspace, member)
                    .await?;
                Ok(Container {
                    scope: Scope::Private(caller.user_id.clone()),
                    folder_id: None,
                })
            }
            Target::Teamspace(id) => self.enter_teamspace(caller, workspace, id).await,
            Target::Folder(id) => self.enter_folder(caller, workspace, id).await,
            Target::Below(id) => self.enter_document(caller, workspace, id).await,
        }
    }

    async fn enter_teamspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &TeamspaceId,
    ) -> AppResult<Container> {
        let teamspace = self.teamspaces.get(&caller.tenant_id, id).await?;
        let teamspace = teamspace.ok_or_else(|| AppError::not_found("teamspace not found"))?;
        if teamspace.workspace_id != *workspace {
            return Err(AppError::validation(
                "teamspace belongs to another workspace",
            ));
        }
        self.access
            .require_teamspace(caller, &teamspace, Role::Editor)
            .await?;
        Ok(Container {
            scope: Scope::Teamspace(teamspace.id),
            folder_id: None,
        })
    }

    async fn enter_folder(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &FolderId,
    ) -> AppResult<Container> {
        let (folder, role) = self.visible_folder(caller, id).await?;
        if folder.workspace_id != *workspace {
            return Err(AppError::validation("folder belongs to another workspace"));
        }
        if role < Role::Editor {
            return Err(AppError::not_authorized("requires edit on the folder"));
        }
        Ok(folder.inside())
    }

    /// A folder the caller cannot see is reported as missing.
    pub async fn visible_folder(
        &self,
        caller: &CallerContext,
        id: &FolderId,
    ) -> AppResult<(Folder, Role)> {
        let missing = || AppError::not_found("folder not found");
        let folder = self.folders.get(&caller.tenant_id, id).await?;
        let folder = folder.ok_or_else(missing)?;
        let role = self.access.folder_role(caller, &folder).await?;
        Ok((folder, role.ok_or_else(missing)?))
    }

    async fn enter_document(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &DocumentId,
    ) -> AppResult<Container> {
        let missing = || AppError::not_found("parent document not found");
        let parent = self.documents.get(&caller.tenant_id, id).await?;
        let parent = parent.filter(|parent| !parent.trashed);
        let parent = parent.ok_or_else(missing)?;
        let role = self.access.document_role(caller, &parent).await?;
        let role = role.ok_or_else(missing)?;
        if parent.workspace_id != *workspace {
            return Err(AppError::validation(
                "parent document belongs to another workspace",
            ));
        }
        let container = parent.container();
        // What is created there belongs to the owner of that private space.
        let required = match container.is_private_space() {
            true => Role::Owner,
            false => Role::Editor,
        };
        if role < required {
            return Err(AppError::not_authorized(&format!(
                "requires {} on the parent document",
                required.as_str()
            )));
        }
        Ok(container)
    }

    /// Fails unless the caller may take an item out of its container and into `to`,
    /// which `enter` has checked. Leaving ends the access of people who had it
    /// through the container, so it takes an owner of the item. Among the folders of
    /// one teamspace or owner it is enough to write on the item and its container.
    pub async fn require_leave(
        &self,
        caller: &CallerContext,
        item: Leaving<'_>,
        to: &Container,
    ) -> AppResult<()> {
        if item.role == Some(Role::Owner) {
            return Ok(());
        }
        if !item.from.is_near(to) {
            return Err(AppError::not_authorized("only an owner may move it there"));
        }
        let container = self.container_role(caller, item.workspace, item.from);
        if item.role.min(container.await?) < Some(Role::Editor) {
            return Err(AppError::not_authorized(
                "requires editor on it and on what contains it",
            ));
        }
        Ok(())
    }

    /// The caller's role on what contains an item.
    pub async fn container_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        container: &Container,
    ) -> AppResult<Option<Role>> {
        if let Some(id) = &container.folder_id {
            return match self.folders.get(&caller.tenant_id, id).await? {
                Some(folder) => self.access.folder_role(caller, &folder).await,
                None => Ok(None),
            };
        }
        match &container.scope {
            Scope::Teamspace(teamspace) => {
                self.access
                    .inherited_role(caller, workspace, teamspace)
                    .await
            }
            Scope::Private(owner) => {
                let is_owner = *owner == caller.user_id;
                Ok(Place::Private { is_owner }.role())
            }
        }
    }

    /// Fails unless the caller may write on what contains an item, or owns the item.
    /// Removing it for good takes it away from everyone who has access through the
    /// container, which a share of the item alone must not allow.
    pub async fn require_removal(
        &self,
        caller: &CallerContext,
        item: Leaving<'_>,
    ) -> AppResult<()> {
        if item.role == Some(Role::Owner) {
            return Ok(());
        }
        let container = self.container_role(caller, item.workspace, item.from);
        if container.await? < Some(Role::Editor) {
            return Err(AppError::not_authorized(
                "requires edit on what contains it",
            ));
        }
        Ok(())
    }
}
