use cyberarche_domain::DomainError;
use thiserror::Error;

pub type AppResult<T> = Result<T, AppError>;

/// A failure of a use case or port. Inbound adapters map `Domain` to a specific
/// response and treat `Internal` as an unexpected fault.
#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Domain(#[from] DomainError),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// An error response from another service, kept so callers can explain it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct UpstreamStatus {
    pub status: u16,
    pub message: String,
}

impl AppError {
    pub fn upstream(status: u16, message: &str) -> Self {
        let message = message.to_owned();
        anyhow::Error::new(UpstreamStatus { status, message }).into()
    }

    pub fn upstream_status(&self) -> Option<u16> {
        match self {
            Self::Domain(_) => None,
            Self::Internal(error) => Some(error.downcast_ref::<UpstreamStatus>()?.status),
        }
    }

    pub fn not_found(message: &str) -> Self {
        DomainError::NotFound(message.to_owned()).into()
    }

    pub fn not_authorized(message: &str) -> Self {
        DomainError::NotAuthorized(message.to_owned()).into()
    }

    pub fn not_authenticated(message: &str) -> Self {
        DomainError::NotAuthenticated(message.to_owned()).into()
    }

    pub fn conflict(message: &str) -> Self {
        DomainError::Conflict(message.to_owned()).into()
    }

    pub fn validation(message: &str) -> Self {
        DomainError::ValidationFailed(message.to_owned()).into()
    }

    /// Whether another service that is needed for the answer did not give one.
    pub fn is_unavailable(&self) -> bool {
        matches!(self.domain(), Some(DomainError::UpstreamUnavailable(_)))
    }

    pub fn domain(&self) -> Option<&DomainError> {
        match self {
            Self::Domain(error) => Some(error),
            Self::Internal(_) => None,
        }
    }
}
