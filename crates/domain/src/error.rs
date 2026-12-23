//! Domain errors. The single inbound seam maps these to transport codes.

use thiserror::Error;

pub type DomainResult<T> = Result<T, DomainError>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    /// The resource does not exist, or is outside the caller's scope.
    #[error("{0}")]
    NotFound(String),
    /// The caller lacks the permission required for this action.
    #[error("{0}")]
    NotAuthorized(String),
    /// The caller could not be identified.
    #[error("{0}")]
    NotAuthenticated(String),
    /// Structurally valid, but violates a domain invariant.
    #[error("{0}")]
    ValidationFailed(String),
    /// Conflicts with current state.
    #[error("{0}")]
    Conflict(String),
    /// A dependent service cannot serve the request right now.
    #[error("{0}")]
    UpstreamUnavailable(String),
}

impl DomainError {
    pub fn validation(message: impl Into<String>) -> Self {
        Self::ValidationFailed(message.into())
    }
}
