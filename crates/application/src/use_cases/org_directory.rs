//! Users of the caller's organization (org-directory spec).

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::identity::{Directory, DirectoryPage, DirectoryUser};
use cyberarche_domain::DomainError;
use cyberarche_domain::ids::UserId;
use std::sync::Arc;

const LOOKUP_PAGE_SIZE: usize = 200;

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
        let Some(directory) = &self.directory else {
            let message = "user directory is not configured".to_owned();
            return Err(DomainError::UpstreamUnavailable(message).into());
        };
        directory
            .list_org_users(caller.tenant_id.as_str(), search, page, page_size)
            .await
    }

    /// Fails unless the directory lists the user as active in the caller's
    /// organization. Without an answer nobody is let in: a person who cannot be
    /// checked may be an outsider.
    pub async fn require_colleague(&self, caller: &CallerContext, user: &UserId) -> AppResult<()> {
        let mut seen = 0;
        for page in 1.. {
            let listed = self
                .list_org_users(caller, None, page, LOOKUP_PAGE_SIZE)
                .await?;
            let is_colleague = |known: &DirectoryUser| known.is_active && known.id == user.as_str();
            if listed.users.iter().any(is_colleague) {
                return Ok(());
            }
            seen += listed.users.len();
            if listed.users.is_empty() || seen >= listed.total {
                break;
            }
        }
        Err(AppError::validation(
            "only active members of your organization can be given access",
        ))
    }
}
