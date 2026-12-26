use crate::error::{AppError, AppResult};
use cyberarche_domain::DomainError;
use cyberarche_domain::memberships::Role;

/// What is known of a caller's role on something. The two ends differ when a question
/// got no answer, which never decides access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// What the caller has at least.
    known: Option<Role>,
    /// What the caller has at most.
    possible: Option<Role>,
}

impl Level {
    pub fn between(known: Option<Role>, possible: Option<Role>) -> Self {
        Self {
            known,
            possible: possible.max(known),
        }
    }

    pub fn exactly(role: Option<Role>) -> Self {
        Self::between(role, role)
    }

    pub fn known(self) -> Option<Role> {
        self.known
    }

    /// With another source that gives this role: no source lowers what another gives.
    pub fn or(self, role: Role) -> Self {
        Self::between(self.known.max(Some(role)), self.possible)
    }

    /// The lower of this and a role that is known. Where that is lower than all that this
    /// can be, what is missing here does not matter.
    pub fn at_most(self, role: Option<Role>) -> Self {
        Self::between(self.known.min(role), self.possible.min(role))
    }

    /// Fails unless all of it is known.
    pub fn role(self) -> AppResult<Option<Role>> {
        match self.known == self.possible {
            true => Ok(self.known),
            false => Err(no_answer()),
        }
    }

    /// Whether the caller has at least this role. Fails when that is not known.
    pub fn reaches(self, required: Role) -> AppResult<bool> {
        if self.known >= Some(required) {
            return Ok(true);
        }
        match self.possible < Some(required) {
            true => Ok(false),
            false => Err(no_answer()),
        }
    }

    /// What the caller is known to have, unless it is not enough.
    pub fn require(self, required: Role, target: &str) -> AppResult<Role> {
        let is_enough = self.reaches(required)?;
        self.known.filter(|_| is_enough).ok_or_else(|| {
            AppError::not_authorized(&format!("requires {} on {target}", required.as_str()))
        })
    }
}

fn no_answer() -> AppError {
    let message = "access cannot be checked right now, try again";
    DomainError::UpstreamUnavailable(message.to_owned()).into()
}
