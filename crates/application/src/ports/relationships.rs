//! The relationship graph of the identity service, which can answer who may do what
//! (relationship-permissions spec).

use async_trait::async_trait;
use cyberarche_domain::ids::{FolderId, UserId};
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, Permission, Relationship};
use std::collections::BTreeSet;
use thiserror::Error;

/// How many writes and deletes together, or checks, one call can have.
pub const MAX_ITEMS: usize = 100;

/// What the client of the service needs to be allowed.
pub const SCOPES: [&str; 3] = ["rebac:manage", "rebac:check", "rebac:read"];

pub type RelationshipResult<T> = Result<T, RelationshipError>;

/// None of these says anything about access.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RelationshipError {
    /// Unreachable, too slow, overloaded or failing. Whether a write took effect is
    /// not known.
    #[error("no answer about relationships: {0}")]
    Unavailable(String),
    /// The credentials are refused, or the client lacks a permission.
    #[error("the service client is refused: {0}")]
    NotPermitted(String),
    #[error("the identity service does not support relationships")]
    Unsupported,
    #[error("no relationship model is installed")]
    NoModel,
    /// One operation of a batch cannot be done, so none was.
    #[error("{operation} {index} is refused: {reason}")]
    RefusedOperation {
        operation: Operation,
        /// The position among the writes or among the deletes.
        index: usize,
        /// Whether it names a user that the service does not know.
        is_unknown_user: bool,
        reason: String,
    },
    /// The request itself is wrong. Repeating it does not help.
    #[error("the request is refused: {0}")]
    Rejected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Write,
    Delete,
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Write => "write",
            Self::Delete => "delete",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Decision {
    Allowed,
    Denied,
    /// The graph could not be followed to an end. This is not a denial.
    NoAnswer,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Check {
    pub object: ObjectRef,
    pub permission: Permission,
    /// Whether it is about what a folder gives on everything inside it.
    pub is_inside: bool,
}

impl Check {
    pub fn on(object: impl Into<ObjectRef>, permission: Permission) -> Self {
        Self {
            object: object.into(),
            permission,
            is_inside: false,
        }
    }

    pub fn inside(folder: &FolderId, permission: Permission) -> Self {
        Self {
            is_inside: true,
            ..Self::on(folder, permission)
        }
    }

    /// The name of the permission in the model.
    pub fn permission_name(&self) -> &'static str {
        match self.is_inside {
            true => self.permission.inside(),
            false => self.permission.as_str(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelationshipBatch {
    pub writes: Vec<Relationship>,
    pub deletes: Vec<Relationship>,
}

#[async_trait]
pub trait Relationships: Send + Sync {
    /// Does all of it or nothing. Writing what is there and deleting what is not
    /// succeed, so a batch can be repeated. A write names a user with an account.
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()>;

    /// Whether the user may do each of up to `MAX_ITEMS` things, in their order.
    /// A user without an active account may do nothing.
    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>>;

    async fn check(&self, user: &UserId, check: &Check) -> RelationshipResult<Decision> {
        let decisions = self.check_bulk(user, std::slice::from_ref(check)).await?;
        Ok(decisions.first().copied().unwrap_or(Decision::NoAnswer))
    }

    /// All relationships of which this is the object, not those that lead to it.
    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>>;

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>>;

    /// Replaces the model. Refused while stored relationships do not fit the new one.
    async fn write_model(&self, model: &RelationshipModel) -> RelationshipResult<()>;

    /// Those of `SCOPES` that the client does not have now.
    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>>;
}
