//! Workspace members (workspace-members spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::identity::DirectoryUser;
use crate::ports::repositories::MembershipRepository;
use crate::ports::telemetry::Clock;
use crate::use_cases::org_directory::OrgDirectoryUseCases;
use cyberarche_domain::DomainError;
use cyberarche_domain::ids::{UserId, WorkspaceId};
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use std::collections::HashMap;
use std::sync::Arc;

const ENRICH_PAGE_SIZE: usize = 200;
const ENRICH_MAX_PAGES: usize = 10;

/// A membership with directory details, when they are available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMember {
    pub membership: WorkspaceMembership,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
}

/// Fails when nobody but `user` owns the workspace.
pub(crate) async fn ensure_another_owner(
    memberships: &dyn MembershipRepository,
    workspace: &WorkspaceId,
    user: &UserId,
) -> AppResult<()> {
    let members = memberships.list_workspace_members(workspace).await?;
    if members
        .iter()
        .any(|member| member.role == Role::Owner && member.user_id != *user)
    {
        return Ok(());
    }
    Err(DomainError::Conflict("a workspace must keep at least one owner".to_owned()).into())
}

pub struct WorkspaceMemberUseCases {
    pub memberships: Arc<dyn MembershipRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub org_directory: OrgDirectoryUseCases,
}

impl WorkspaceMemberUseCases {
    pub async fn list_members(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<WorkspaceMember>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let members = self.memberships.list_workspace_members(workspace).await?;
        let mut users = self.directory_users(caller).await?;
        let enrich = |membership: WorkspaceMembership| {
            let user = users.remove(membership.user_id.as_str());
            let (email, avatar_url) = user.map_or((None, None), |u| (u.email, u.avatar_url));
            // The caller's own claims fill in a missing directory entry.
            let own = (membership.user_id == caller.user_id).then(|| caller.email.clone());
            WorkspaceMember {
                email: email.or(own.flatten()),
                avatar_url,
                membership,
            }
        };
        Ok(members.into_iter().map(enrich).collect())
    }

    pub async fn set_member_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        user: &UserId,
        role: Role,
    ) -> AppResult<WorkspaceMembership> {
        self.access
            .current()
            .require_workspace(caller, workspace, Role::Owner)
            .await?;
        let current = self.membership(workspace, user).await?;
        if current.role == Role::Owner && role != Role::Owner {
            ensure_another_owner(&*self.memberships, workspace, user).await?;
        }
        self.org_directory
            .require_colleague(caller, user, Some(current.role), role)
            .await?;
        let updated = WorkspaceMembership {
            role,
            granted_at: self.clock.now(),
            ..current
        };
        self.memberships.add_workspace_member(&updated).await?;
        self.access.changed(workspace, workspace).await;
        Ok(updated)
    }

    pub async fn remove_member(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<()> {
        self.access
            .current()
            .require_workspace(caller, workspace, Role::Owner)
            .await?;
        if self.membership(workspace, user).await?.role == Role::Owner {
            ensure_another_owner(&*self.memberships, workspace, user).await?;
        }
        self.memberships
            .remove_workspace_member(workspace, user)
            .await?;
        self.access.changed(workspace, workspace).await;
        Ok(())
    }

    async fn membership(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<WorkspaceMembership> {
        let membership = self.memberships.workspace_role(workspace, user).await?;
        membership.ok_or_else(|| AppError::not_found("member not found"))
    }

    /// Directory users by id. An unavailable directory yields none, because
    /// missing details are no reason to fail the listing.
    async fn directory_users(
        &self,
        caller: &CallerContext,
    ) -> AppResult<HashMap<String, DirectoryUser>> {
        let mut users = HashMap::new();
        let Some(directory) = self
            .org_directory
            .directory
            .as_ref()
            .filter(|_| caller.has_org())
        else {
            return Ok(users);
        };
        let org = caller.tenant_id.as_str();
        for page in 1..=ENRICH_MAX_PAGES {
            let result = match directory
                .list_org_users(org, None, page, ENRICH_PAGE_SIZE)
                .await
            {
                Err(AppError::Domain(DomainError::UpstreamUnavailable(_))) => {
                    return Ok(HashMap::new());
                }
                other => other?,
            };
            let last = result.users.is_empty();
            users.extend(result.users.into_iter().map(|user| (user.id.clone(), user)));
            if last || users.len() >= result.total {
                break;
            }
        }
        Ok(users)
    }
}
