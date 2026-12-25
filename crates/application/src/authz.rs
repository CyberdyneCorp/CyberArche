//! Role resolution and permission checks (permissions-sharing spec). They live
//! here so the HTTP, realtime and MCP adapters cannot diverge.

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::MembershipRepository;
use crate::ports::sharing::ShareLinkRepository;
use crate::ports::teamspaces::TeamspaceRepository;
use crate::ports::telemetry::Clock;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::{Folder, GrantedFolder, MAX_WALK};
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentAccess, Place, Role};
use cyberarche_domain::sharing::SharePermission;
use cyberarche_domain::teamspaces::Teamspace;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

#[derive(Clone)]
pub struct AccessControl {
    memberships: Arc<dyn MembershipRepository>,
    teamspaces: Arc<dyn TeamspaceRepository>,
    share_links: Arc<dyn ShareLinkRepository>,
    folders: Arc<dyn FolderRepository>,
    clock: Arc<dyn Clock>,
}

fn at_least(role: Option<Role>, required: Role, target: &str) -> AppResult<Role> {
    role.filter(|role| *role >= required).ok_or_else(|| {
        AppError::not_authorized(&format!("requires {} on {target}", required.as_str()))
    })
}

/// Each id once, so that a query gets no more of them than it needs.
pub(crate) fn distinct<T: Clone + Eq + Hash>(ids: impl Iterator<Item = T>) -> Vec<T> {
    ids.collect::<HashSet<_>>().into_iter().collect()
}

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

impl AccessControl {
    pub fn new(
        memberships: Arc<dyn MembershipRepository>,
        teamspaces: Arc<dyn TeamspaceRepository>,
        share_links: Arc<dyn ShareLinkRepository>,
        folders: Arc<dyn FolderRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            memberships,
            teamspaces,
            share_links,
            folders,
            clock,
        }
    }

    pub async fn workspace_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Option<Role>> {
        let membership = self
            .memberships
            .workspace_role(workspace, &caller.user_id)
            .await?;
        Ok(membership.map(|membership| membership.role))
    }

    pub async fn require_workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        required: Role,
    ) -> AppResult<Role> {
        at_least(
            self.workspace_role(caller, workspace).await?,
            required,
            "workspace",
        )
    }

    pub async fn teamspace_role(
        &self,
        caller: &CallerContext,
        teamspace: &TeamspaceId,
    ) -> AppResult<Option<Role>> {
        let membership = self
            .teamspaces
            .member_role(teamspace, &caller.user_id)
            .await?;
        Ok(membership.map(|membership| membership.role))
    }

    /// The stronger of the caller's teamspace and workspace roles.
    pub async fn inherited_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Option<Role>> {
        let place = Place::Teamspace {
            workspace: self.workspace_role(caller, workspace).await?,
            teamspace: self.teamspace_role(caller, teamspace).await?,
        };
        Ok(place.role())
    }

    pub async fn require_teamspace(
        &self,
        caller: &CallerContext,
        teamspace: &Teamspace,
        required: Role,
    ) -> AppResult<Role> {
        let role = self
            .inherited_role(caller, &teamspace.workspace_id, &teamspace.id)
            .await?;
        at_least(role, required, "teamspace")
    }

    pub async fn folder_role(
        &self,
        caller: &CallerContext,
        folder: &Folder,
    ) -> AppResult<Option<Role>> {
        let roles = self.folder_roles(caller, std::slice::from_ref(folder));
        Ok(roles.await?.into_iter().next().flatten())
    }

    /// The caller's effective role on each folder, in their order: the strongest of
    /// their role in its teamspace, or as its owner, and those on the folders above
    /// it. As many queries for one folder as for all of a workspace.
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

    /// The folders that the caller may at least view, in their order, with their role.
    pub async fn visible_folders(
        &self,
        caller: &CallerContext,
        folders: Vec<Folder>,
    ) -> AppResult<Vec<(Folder, Role)>> {
        let roles = self.folder_roles(caller, &folders).await?;
        let visible = folders.into_iter().zip(roles);
        Ok(visible
            .filter_map(|(folder, role)| Some((folder, role?)))
            .collect())
    }

    /// Only folders of the caller's organization are found, so folder grants never
    /// reach into another one.
    pub(crate) async fn folders_above(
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

    pub async fn document_role(
        &self,
        caller: &CallerContext,
        document: &Document,
    ) -> AppResult<Option<Role>> {
        let roles = self.roles(caller, &[document]).await?;
        Ok(roles.into_iter().next().flatten())
    }

    /// The caller's effective role on each document, in their order: none on those of
    /// another organization, whatever was given to them there. The number of queries
    /// does not depend on the number of documents.
    pub async fn document_roles(
        &self,
        caller: &CallerContext,
        documents: &[Document],
    ) -> AppResult<Vec<Option<Role>>> {
        self.roles(caller, &documents.iter().collect::<Vec<_>>())
            .await
    }

    async fn roles(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
    ) -> AppResult<Vec<Option<Role>>> {
        let is_own = |document: &Document| document.tenant_id == caller.tenant_id;
        let mut access = self.standing_access(caller, documents).await?;
        // No link gives more than this.
        let most = Some(SharePermission::Edit.as_role());
        let improvable = documents
            .iter()
            .zip(&access)
            .filter(|(document, access)| is_own(document) && access.role() < most)
            .map(|(document, _)| document.id.clone());
        let links = self.link_roles(caller, &distinct(improvable)).await?;
        for (document, access) in documents.iter().zip(&mut access) {
            access.link = links.get(&document.id).copied();
        }
        let roles = documents.iter().zip(access);
        let roles = roles.map(|(document, access)| access.role().filter(|_| is_own(document)));
        Ok(roles.collect())
    }

    /// What the caller has on each document without share links.
    async fn standing_access(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
    ) -> AppResult<Vec<DocumentAccess>> {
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
        let access = documents.iter().map(|document| DocumentAccess {
            place: spaces.place(caller, *document),
            folders: above.role(document.folder_id.as_ref()),
            grant: grants.get(&document.id).copied(),
            link: None,
        });
        Ok(access.collect())
    }

    /// The roles that count for the place of each item. A workspace role gives
    /// nothing on a private one.
    pub(crate) async fn space_roles<'a, T: Into<Located<'a>>>(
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

    pub(crate) async fn roles_in(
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

    /// The strongest role that usable links give on each document.
    async fn link_roles(
        &self,
        caller: &CallerContext,
        documents: &[DocumentId],
    ) -> AppResult<HashMap<DocumentId, Role>> {
        let now = self.clock.now();
        let opened = self
            .share_links
            .opened_links(documents, &caller.user_id)
            .await?;
        let mut roles = HashMap::new();
        for link in opened.into_iter().filter(|link| link.is_usable(now)) {
            let role = link.permission.as_role();
            let strongest = roles.entry(link.document_id).or_insert(role);
            *strongest = role.max(*strongest);
        }
        Ok(roles)
    }

    pub async fn require_document(
        &self,
        caller: &CallerContext,
        document: &Document,
        required: Role,
    ) -> AppResult<Role> {
        at_least(
            self.document_role(caller, document).await?,
            required,
            "document",
        )
    }

    /// The documents that the caller may at least view, in their order.
    pub async fn visible(
        &self,
        caller: &CallerContext,
        documents: Vec<Document>,
    ) -> AppResult<Vec<Document>> {
        let roles = self.document_roles(caller, &documents).await?;
        let visible = documents.into_iter().zip(roles);
        let visible = visible.filter(|(_, role)| role.is_some());
        Ok(visible.map(|(document, _)| document).collect())
    }
}
