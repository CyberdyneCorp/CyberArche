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
use cyberarche_domain::memberships::{Role, effective_role};
use cyberarche_domain::sharing::SharePermission;
use cyberarche_domain::teamspaces::Teamspace;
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
        let teamspace = self.teamspace_role(caller, teamspace).await?;
        Ok(teamspace.max(self.workspace_role(caller, workspace).await?))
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
            None => Ok((folder.created_by == caller.user_id).then_some(Role::Owner)),
        }
    }

    /// The caller's effective role on a document: their standing role, or what
    /// the links they opened give them if that is more. So a link never lowers
    /// access, and what it gave ends with the link.
    pub async fn document_role(
        &self,
        caller: &CallerContext,
        document: &Document,
    ) -> AppResult<Option<Role>> {
        let standing = self.standing_role(caller, document).await?;
        // No link gives more than this.
        if standing >= Some(SharePermission::Edit.as_role()) {
            return Ok(standing);
        }
        Ok(standing.max(self.link_role(caller, &document.id).await?))
    }

    async fn link_role(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
    ) -> AppResult<Option<Role>> {
        let now = self.clock.now();
        let opened = self
            .share_links
            .opened_links(document, &caller.user_id)
            .await?;
        let usable = opened.iter().filter(|link| link.is_usable(now));
        Ok(usable.map(|link| link.permission.as_role()).max())
    }

    /// The caller's role without share links.
    ///
    /// A document outside any teamspace is private: only a grant or being its
    /// creator gives access, and the workspace role does not. In a teamspace the
    /// strongest inherited role applies unless a grant overrides it.
    async fn standing_role(
        &self,
        caller: &CallerContext,
        document: &Document,
    ) -> AppResult<Option<Role>> {
        let grant = self
            .memberships
            .document_grant(&document.id, &caller.user_id)
            .await?;
        let grant = grant.map(|grant| grant.role);
        let Some(teamspace) = &document.teamspace_id else {
            let creator = caller.user_id == document.created_by;
            return Ok(grant.or(creator.then_some(Role::Owner)));
        };
        let workspace_role = self.workspace_role(caller, &document.workspace_id).await?;
        let teamspace_role = self.teamspace_role(caller, teamspace).await?;
        Ok(effective_role(workspace_role, grant, teamspace_role))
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

    /// The documents the caller may at least view, up to `limit`.
    pub async fn visible(
        &self,
        caller: &CallerContext,
        documents: Vec<Document>,
        limit: usize,
    ) -> AppResult<Vec<Document>> {
        let mut visible = Vec::new();
        for document in documents {
            if visible.len() >= limit {
                break;
            }
            if self.document_role(caller, &document).await?.is_some() {
                visible.push(document);
            }
        }
        Ok(visible)
    }
}
