//! Objects whose access changed and whose relationships are not delivered yet
//! (relationship-permissions spec). Storage queues them by itself with every change.

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use std::collections::{BTreeSet, HashSet};

/// The right to deliver one object, until the lease ends or is lost to another relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub object: ObjectRef,
    /// Another one is stored when the object changes again.
    pub version: i64,
    /// How often it was claimed since the last delivery, this time included.
    pub attempts: u32,
    pub token: String,
}

/// What the graph may have for an object. It has nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub relationships: BTreeSet<Relationship>,
    /// Whether the graph has all of them, because the last delivery came to its end.
    pub is_confirmed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waiting {
    /// Objects with a change of access.
    pub changes: u64,
    /// Objects that are only looked at again.
    pub again: u64,
    /// When the oldest of `changes` was made.
    pub oldest_change: Option<DateTime<Utc>>,
    /// The most attempts that one object had.
    pub attempts: u32,
}

/// Held by the one process that compares.
pub type Turn = Box<dyn Send>;

#[async_trait]
pub trait AccessChanges: Send + Sync {
    /// Takes an object that nobody else delivers, changes of access first. The lease
    /// goes by the name `token`.
    async fn claim(
        &self,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>>;

    /// As `claim`, for this object only. `None` also when it is not queued.
    async fn claim_object(
        &self,
        object: &ObjectRef,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>>;

    /// `None` when only the graph can tell.
    async fn delivered(&self, object: &ObjectRef) -> AppResult<Option<Known>>;

    /// Extends the lease and stores what the graph may have from now on, unconfirmed.
    /// Returns false, and does nothing, when the lease is lost.
    async fn remember(
        &self,
        claim: &Claim,
        possible: &BTreeSet<Relationship>,
        until: DateTime<Utc>,
    ) -> AppResult<bool>;

    /// Stores what the graph has and takes the object out of the queue, unless it
    /// changed since the claim. Returns false, and does nothing, when the lease is lost.
    async fn finish(
        &self,
        claim: &Claim,
        delivered: &BTreeSet<Relationship>,
        now: DateTime<Utc>,
    ) -> AppResult<bool>;

    /// Ends the lease and leaves the object alone until `retry_at` or the next change. If
    /// it changed since the claim it stays due, because nobody tried that change yet.
    async fn postpone(&self, claim: &Claim, retry_at: DateTime<Utc>, error: &str) -> AppResult<()>;

    /// Queues those of `objects` that are not queued, behind changes of access, and
    /// forgets what was delivered for them. Returns how many those were.
    async fn queue_again(&self, objects: &[ObjectRef]) -> AppResult<usize>;

    /// Ids of the stored objects of a type, and of those that something was delivered
    /// for, in their order after `after`.
    async fn objects(
        &self,
        kind: ObjectType,
        after: Option<&str>,
        limit: usize,
    ) -> AppResult<Vec<String>>;

    /// Those of `objects` that are queued, in any order.
    async fn queued(&self, objects: &[ObjectRef]) -> AppResult<Vec<ObjectRef>>;

    /// Those of `objects` with a change of access that is not delivered yet, on themselves
    /// or on something that gives access to them. What a document is in is not looked up;
    /// ask about it as well.
    async fn changing(&self, objects: &[ObjectRef]) -> AppResult<HashSet<ObjectRef>>;

    /// The workspaces of the folders and documents, without those in the trash, that the
    /// access to `object` passes on to. Usually that is its own, if there are any.
    async fn workspaces_inside(&self, object: &ObjectRef) -> AppResult<Vec<WorkspaceId>>;

    async fn waiting(&self) -> AppResult<Waiting>;

    /// `None` while another process has the turn. It ends when the value is dropped.
    async fn comparison_turn(&self) -> AppResult<Option<Turn>>;
}
