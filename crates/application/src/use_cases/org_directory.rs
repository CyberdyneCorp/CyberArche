//! Users of the caller's organization (org-directory spec).

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::identity::{Directory, DirectoryPage};
use cyberarche_domain::DomainError;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::Role;
use std::sync::Arc;

#[derive(Clone)]
pub struct OrgDirectoryUseCases {
    pub directory: Option<Arc<dyn Directory>>,
}

impl OrgDirectoryUseCases {
    /// The organization comes from the caller's claims, never from the request.
    pub async fn list_org_users(
        &self,
        caller: &CallerContext,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> AppResult<DirectoryPage> {
        if !caller.has_org() {
            return Ok(DirectoryPage {
                users: Vec::new(),
                total: 0,
                page,
                page_size,
            });
        }
        self.directory()?
            .list_org_users(caller.tenant_id.as_str(), search, page, page_size)
            .await
    }

    /// Fails unless the user may get `role` in the caller's organization, when they
    /// have `current` there. More access is only for active members, and without an
    /// answer from the directory nobody gets any: a person who cannot be checked may
    /// be an outsider. Less access never needs the directory.
    pub async fn require_colleague(
        &self,
        caller: &CallerContext,
        user: &UserId,
        current: Option<Role>,
        role: Role,
    ) -> AppResult<()> {
        if Some(role) <= current {
            return Ok(());
        }
        if !caller.has_org() {
            return Err(not_a_colleague());
        }
        let org = caller.tenant_id.as_str();
        let member = self.directory()?.find_member(org, user.as_str()).await?;
        let member = member.filter(|member| member.is_active);
        member.map(|_| ()).ok_or_else(not_a_colleague)
    }

    fn directory(&self) -> AppResult<&dyn Directory> {
        let message = || "user directory is not configured".to_owned();
        let directory = self.directory.as_deref();
        Ok(directory.ok_or_else(|| DomainError::UpstreamUnavailable(message()))?)
    }
}

/// The same for everyone, so that it does not tell which accounts exist.
pub(crate) fn not_a_colleague() -> AppError {
    AppError::validation("only active members of your organization can be given access")
}
