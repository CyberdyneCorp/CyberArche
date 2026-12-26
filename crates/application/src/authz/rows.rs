//! The local rules: access as the stored rows give it (permissions-sharing spec).

use super::distinct;
use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::MembershipRepository;
use crate::ports::teamspaces::TeamspaceRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::{Folder, GrantedFolder, MAX_WALK};
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentAccess, Place, Role};
use std::collections::HashMap;
use std::sync::Arc;

/// What decides the place of a document or folder.
#[derive(Clone, Copy)]
pub(crate) struct Located<'a> {
    tenant: &'a TenantId,
    workspace: &'a WorkspaceId,
    teamspace: Option<&'a TeamspaceId>,
    owner: &'a UserId,
}

impl<'a> From<&'a Document> for Located<'a> {
    fn from(document: &'a Document) -> Self {
        Self {
            tenant: &document.tenant_id,
            workspace: &document.workspace_id,
            teamspace: document.teamspace_id.as_ref(),
            owner: &document.owner_id,
        }
    }
}

impl<'a> From<&'a Folder> for Located<'a> {
    fn from(folder: &'a Folder) -> Self {
        Self {
            tenant: &folder.tenant_id,
            workspace: &folder.workspace_id,
            teamspace: folder.teamspace_id.as_ref(),
            owner: &folder.owner_id,
        }
    }
}

/// The caller's roles on the workspaces and teamspaces of some items.
pub(crate) struct SpaceRoles {
    workspaces: HashMap<WorkspaceId, Role>,
    teamspaces: HashMap<TeamspaceId, Role>,
}

impl SpaceRoles {
    pub(crate) fn workspace(&self, id: &WorkspaceId) -> Option<Role> {
        self.workspaces.get(id).copied()
    }

    pub(crate) fn place<'a>(&self, caller: &CallerContext, item: impl Into<Located<'a>>) -> Place {
        let item = item.into();
        if *item.tenant != caller.tenant_id {
            return Place::Elsewhere;
        }
        match item.teamspace {
            Some(teamspace) => Place::Teamspace {
                workspace: self.workspace(item.workspace),
                teamspace: self.teamspaces.get(teamspace).copied(),
            },
            None => Place::Private {
                is_owner: *item.owner == caller.user_id,
            },
        }
    }
}

/// Some folders and all that contain them, with what each gives the caller.
pub(crate) struct FoldersAbove {
    folders: HashMap<FolderId, GrantedFolder>,
    user: UserId,
}

impl FoldersAbove {
    /// A folder and those that contain it, the innermost first.
    pub(crate) fn chain(&self, folder: Option<&FolderId>) -> impl Iterator<Item = &GrantedFolder> {
        let first = folder.and_then(|id| self.folders.get(id));
        let next = |inner: &&GrantedFolder| {
            let parent = inner.folder.parent_folder_id.as_ref();
            parent.and_then(|id| self.folders.get(id))
        };
        std::iter::successors(first, next).take(MAX_WALK)
    }

    /// What the caller has on everything in `folder` through it and those above it.
    pub(crate) fn role(&self, folder: Option<&FolderId>) -> Option<Role> {
        let roles = self.chain(folder).map(|folder| folder.role(&self.user));
        roles.max().flatten()
    }
}

#[derive(Clone)]
pub(super) struct LocalRules {
    pub memberships: Arc<dyn MembershipRepository>,
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub folders: Arc<dyn FolderRepository>,
}

impl LocalRules {
    pub async fn workspace_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Option<Role>> {
        let user = &caller.user_id;
        let membership = self.memberships.workspace_role(workspace, user).await?;
        Ok(membership.map(|membership| membership.role))
    }

    /// The stronger of the caller's teamspace and workspace roles.
    pub async fn teamspace_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Option<Role>> {
        let user = &caller.user_id;
        let membership = self.teamspaces.member_role(teamspace, user).await?;
        let place = Place::Teamspace {
            workspace: self.workspace_role(caller, workspace).await?,
            teamspace: membership.map(|membership| membership.role),
        };
        Ok(place.role())
    }

    /// The strongest of the caller's role in the teamspace of each folder, or as its
    /// owner, and those on the folders above it. As many queries for one folder as for
    /// all of a workspace.
    pub async fn folder_roles(
        &self,
        caller: &CallerContext,
        folders: &[Folder],
    ) -> AppResult<Vec<Option<Role>>> {
        let ids = distinct(folders.iter().map(|folder| folder.id.clone()));
        let above = self.folders_above(caller, &ids).await?;
        let spaces = self.space_roles(caller, folders).await?;
        let roles = folders.iter().map(|folder| {
            let inherited = spaces.place(caller, folder).role();
            inherited.max(above.role(Some(&folder.id)))
        });
        Ok(roles.collect())
    }

    /// What the caller has on each document without share links. The number of queries
    /// does not depend on the number of documents.
    pub async fn document_roles(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
    ) -> AppResult<Vec<Option<Role>>> {
        let ids = distinct(documents.iter().map(|document| document.id.clone()));
        let grants = self
            .memberships
            .document_grants(&ids, &caller.user_id)
            .await?;
        let grants: HashMap<_, _> = grants
            .into_iter()
            .map(|grant| (grant.document_id, grant.role))
            .collect();
        let spaces = self.space_roles(caller, documents.iter().copied()).await?;
        let folders = documents
            .iter()
            .filter_map(|document| document.folder_id.clone());
        let above = self.folders_above(caller, &distinct(folders)).await?;
        let roles = documents.iter().map(|document| {
            let access = DocumentAccess {
                place: spaces.place(caller, *document),
                folders: above.role(document.folder_id.as_ref()),
                grant: grants.get(&document.id).copied(),
                link: None,
            };
            access.role()
        });
        Ok(roles.collect())
    }

    pub async fn folders_above(
        &self,
        caller: &CallerContext,
        folders: &[FolderId],
    ) -> AppResult<FoldersAbove> {
        let user = &caller.user_id;
        let above = self.folders.with_above(&caller.tenant_id, folders, user);
        let above = above.await?.into_iter();
        Ok(FoldersAbove {
            folders: above.map(|item| (item.folder.id.clone(), item)).collect(),
            user: user.clone(),
        })
    }

    /// The roles that count for the place of each item. A workspace role gives
    /// nothing on a private one.
    pub async fn space_roles<'a, T: Into<Located<'a>>>(
        &self,
        caller: &CallerContext,
        items: impl IntoIterator<Item = T>,
    ) -> AppResult<SpaceRoles> {
        let shared = items.into_iter().map(Into::into);
        let shared: Vec<Located> = shared.filter(|item| item.teamspace.is_some()).collect();
        let workspaces = distinct(shared.iter().map(|item| item.workspace.clone()));
        let teamspaces = shared.iter().filter_map(|item| item.teamspace.cloned());
        let teamspaces = distinct(teamspaces);
        self.roles_in(caller, &workspaces, &teamspaces).await
    }

    pub async fn roles_in(
        &self,
        caller: &CallerContext,
        workspaces: &[WorkspaceId],
        teamspaces: &[TeamspaceId],
    ) -> AppResult<SpaceRoles> {
        let user = &caller.user_id;
        let workspaces = self.memberships.workspace_roles(workspaces, user).await?;
        let teamspaces = self.teamspaces.member_roles(teamspaces, user).await?;
        Ok(SpaceRoles {
            workspaces: workspaces
                .into_iter()
                .map(|member| (member.workspace_id, member.role))
                .collect(),
            teamspaces: teamspaces
                .into_iter()
                .map(|member| (member.teamspace_id, member.role))
                .collect(),
        })
    }
}
