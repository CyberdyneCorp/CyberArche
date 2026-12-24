//! Role resolution and permission checks (permissions-sharing spec). They live
//! here so the HTTP, realtime and MCP adapters cannot diverge.

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::repositories::MembershipRepository;
use crate::ports::sharing::ShareLinkRepository;
use crate::ports::teamspaces::TeamspaceRepository;
use crate::ports::telemetry::Clock;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, TeamspaceId, WorkspaceId};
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
    clock: Arc<dyn Clock>,
}

fn at_least(role: Option<Role>, required: Role, target: &str) -> AppResult<Role> {
    role.filter(|role| *role >= required).ok_or_else(|| {
        AppError::not_authorized(&format!("requires {} on {target}", required.as_str()))
    })
}

/// Each id once, so that a query gets no more of them than it needs.
fn distinct<T: Clone + Eq + Hash>(ids: impl Iterator<Item = T>) -> Vec<T> {
    ids.collect::<HashSet<_>>().into_iter().collect()
}

/// The caller's roles on the workspaces and teamspaces of some documents.
pub(crate) struct SpaceRoles {
    workspaces: HashMap<WorkspaceId, Role>,
    teamspaces: HashMap<TeamspaceId, Role>,
}

impl SpaceRoles {
    pub(crate) fn workspace(&self, id: &WorkspaceId) -> Option<Role> {
        self.workspaces.get(id).copied()
    }

    pub(crate) fn place(&self, caller: &CallerContext, document: &Document) -> Place {
        match &document.teamspace_id {
            Some(teamspace) => Place::Teamspace {
                workspace: self.workspace(&document.workspace_id),
                teamspace: self.teamspaces.get(teamspace).copied(),
            },
            None => Place::Private {
                is_owner: document.created_by == caller.user_id,
            },
        }
    }
}

impl AccessControl {
    pub fn new(
        memberships: Arc<dyn MembershipRepository>,
        teamspaces: Arc<dyn TeamspaceRepository>,
        share_links: Arc<dyn ShareLinkRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            memberships,
            teamspaces,
            share_links,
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

    /// A folder follows its teamspace. Outside any, only its creator has a role.
    pub async fn folder_role(
        &self,
        caller: &CallerContext,
        folder: &Folder,
    ) -> AppResult<Option<Role>> {
        match &folder.teamspace_id {
            Some(teamspace) => {
                self.inherited_role(caller, &folder.workspace_id, teamspace)
                    .await
            }
            None => {
                let is_owner = folder.created_by == caller.user_id;
                Ok(Place::Private { is_owner }.role())
            }
        }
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
        // A workspace role gives nothing on a private document.
        let shared = documents
            .iter()
            .filter(|document| document.teamspace_id.is_some());
        let shared: Vec<_> = shared.copied().collect();
        let spaces = self.space_roles(caller, &shared).await?;
        let access = documents.iter().map(|document| DocumentAccess {
            place: spaces.place(caller, document),
            grant: grants.get(&document.id).copied(),
            link: None,
        });
        Ok(access.collect())
    }

    pub(crate) async fn space_roles(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
    ) -> AppResult<SpaceRoles> {
        let user = &caller.user_id;
        let workspaces = documents
            .iter()
            .map(|document| document.workspace_id.clone());
        let workspaces = distinct(workspaces);
        let workspaces = self.memberships.workspace_roles(&workspaces, user).await?;
        let teamspaces = documents
            .iter()
            .filter_map(|document| document.teamspace_id.clone());
        let teamspaces = distinct(teamspaces);
        let teamspaces = self.teamspaces.member_roles(&teamspaces, user).await?;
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

    /// Moving a document to another container changes who has access, so being an
    /// editor through a link or a grant is not enough: that access could then
    /// outlive the link or the grant.
    pub async fn require_relocation(
        &self,
        caller: &CallerContext,
        document: &Document,
    ) -> AppResult<()> {
        let role = self
            .require_document(caller, document, Role::Editor)
            .await?;
        if role == Role::Owner {
            return Ok(());
        }
        let inherited = match &document.teamspace_id {
            Some(teamspace) => {
                self.inherited_role(caller, &document.workspace_id, teamspace)
                    .await?
            }
            None => None,
        };
        at_least(inherited, Role::Editor, "the container of the document")?;
        Ok(())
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
