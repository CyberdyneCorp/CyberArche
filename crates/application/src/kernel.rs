//! The caller's identity. It comes only from verified token claims
//! (auth-integration spec), and use cases trust nothing else.

use cyberarche_domain::ids::{TenantId, UserId};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerContext {
    pub user_id: UserId,
    pub tenant_id: TenantId,
    pub email: Option<String>,
    pub scopes: BTreeSet<String>,
    pub is_service: bool,
    /// Whether the request may change something. It decides nothing about access, only
    /// whether every check is compared with the relationship graph.
    pub is_changing: bool,
}

impl CallerContext {
    pub fn new(user_id: impl Into<UserId>, tenant_id: impl Into<TenantId>) -> Self {
        Self {
            user_id: user_id.into(),
            tenant_id: tenant_id.into(),
            email: None,
            scopes: BTreeSet::new(),
            is_service: false,
            is_changing: false,
        }
    }

    /// In a personal tenant the tenant is the user, and there is no organization.
    pub fn has_org(&self) -> bool {
        self.tenant_id.as_str() != self.user_id.as_str()
    }
}
