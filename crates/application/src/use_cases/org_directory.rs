//! Users of the caller's organization (org-directory spec).

use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::identity::{Directory, DirectoryPage};
use cyberarche_domain::DomainError;
use std::sync::Arc;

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
}
