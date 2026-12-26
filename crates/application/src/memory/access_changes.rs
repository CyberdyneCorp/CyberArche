use super::documents::{MemoryDocuments, MemoryWorkspaces};
use super::spaces::{MemoryFolders, MemoryTeamspaces};
use crate::error::AppResult;
use crate::ports::access_changes::{AccessChanges, Claim, Known, Turn, Waiting};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use parking_lot::Mutex;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// The in-memory repositories have no triggers: what changes has to be queued with
/// `queue`.
#[derive(Debug, Default)]
pub struct MemoryAccessChanges {
    workspaces: Arc<MemoryWorkspaces>,
    teamspaces: Arc<MemoryTeamspaces>,
    folders: Arc<MemoryFolders>,
    documents: Arc<MemoryDocuments>,
    tables: Mutex<Tables>,
    turn: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Debug, Default)]
struct Tables {
    changes: HashMap<ObjectRef, Change>,
    delivered: HashMap<ObjectRef, Known>,
}

#[derive(Debug, Clone)]
struct Change {
    version: i64,
    is_change: bool,
    changed_at: DateTime<Utc>,
    lease: Option<(String, DateTime<Utc>)>,
    attempts: u32,
    retry_at: Option<DateTime<Utc>>,
}

impl Change {
    fn new(is_change: bool, changed_at: DateTime<Utc>) -> Self {
        Self {
            version: 1,
            is_change,
            changed_at,
            lease: None,
            attempts: 0,
            retry_at: None,
        }
    }

    fn is_due(&self, now: DateTime<Utc>) -> bool {
        let lease = self.lease.as_ref();
        lease.is_none_or(|(_, until)| *until <= now) && self.retry_at.is_none_or(|at| at <= now)
    }
}

impl Tables {
    /// The change while the lease of `claim` lasts.
    fn leased(&mut self, claim: &Claim) -> Option<&mut Change> {
        let change = self.changes.get_mut(&claim.object)?;
        let lease = change.lease.as_ref();
        lease
            .is_some_and(|(token, _)| *token == claim.token)
            .then_some(change)
    }
}

impl MemoryAccessChanges {
    pub fn of(
        workspaces: Arc<MemoryWorkspaces>,
        teamspaces: Arc<MemoryTeamspaces>,
        folders: Arc<MemoryFolders>,
        documents: Arc<MemoryDocuments>,
    ) -> Self {
        Self {
            workspaces,
            teamspaces,
            folders,
            documents,
            ..Self::default()
        }
    }

    pub fn queue(&self, object: ObjectRef, at: DateTime<Utc>) {
        let mut tables = self.tables.lock();
        let change = tables.changes.entry(object);
        let change = change.and_modify(|change| {
            change.version += 1;
            if !change.is_change {
                (change.is_change, change.changed_at) = (true, at);
            }
            change.retry_at = None;
        });
        change.or_insert_with(|| Change::new(true, at));
    }

    fn stored(&self, kind: ObjectType) -> Vec<String> {
        fn texts<T: ToString>(ids: Vec<T>) -> Vec<String> {
            ids.iter().map(ToString::to_string).collect()
        }
        match kind {
            ObjectType::Workspace => texts(self.workspaces.ids()),
            ObjectType::Teamspace => texts(self.teamspaces.ids()),
            ObjectType::Folder => texts(self.folders.ids()),
            ObjectType::Document => texts(self.documents.ids()),
        }
    }
}

#[async_trait]
impl AccessChanges for MemoryAccessChanges {
    async fn claim(
        &self,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>> {
        let mut tables = self.tables.lock();
        let due = tables.changes.iter_mut();
        let due = due.filter(|(_, change)| change.is_due(now));
        let next = due.min_by_key(|(_, change)| (!change.is_change, change.changed_at));
        Ok(next.map(|(object, change)| {
            change.lease = Some((token.to_owned(), until));
            change.attempts += 1;
            Claim {
                object: object.clone(),
                version: change.version,
                attempts: change.attempts,
                token: token.to_owned(),
            }
        }))
    }

    async fn delivered(&self, object: &ObjectRef) -> AppResult<Option<Known>> {
        Ok(self.tables.lock().delivered.get(object).cloned())
    }

    async fn remember(
        &self,
        claim: &Claim,
        possible: &BTreeSet<Relationship>,
        until: DateTime<Utc>,
    ) -> AppResult<bool> {
        let mut tables = self.tables.lock();
        let Some(change) = tables.leased(claim) else {
            return Ok(false);
        };
        change.lease = Some((claim.token.clone(), until));
        let known = Known {
            relationships: possible.clone(),
            is_confirmed: false,
        };
        tables.delivered.insert(claim.object.clone(), known);
        Ok(true)
    }

    async fn finish(
        &self,
        claim: &Claim,
        delivered: &BTreeSet<Relationship>,
        now: DateTime<Utc>,
    ) -> AppResult<bool> {
        let mut tables = self.tables.lock();
        let Some(change) = tables.leased(claim) else {
            return Ok(false);
        };
        if change.version == claim.version {
            tables.changes.remove(&claim.object);
        } else {
            let version = change.version;
            *change = Change {
                version,
                ..Change::new(true, now)
            };
        }
        if delivered.is_empty() {
            tables.delivered.remove(&claim.object);
        } else {
            let known = Known {
                relationships: delivered.clone(),
                is_confirmed: true,
            };
            tables.delivered.insert(claim.object.clone(), known);
        }
        Ok(true)
    }

    async fn postpone(&self, claim: &Claim, retry_at: DateTime<Utc>, _: &str) -> AppResult<()> {
        if let Some(change) = self.tables.lock().leased(claim) {
            let is_same = change.version == claim.version;
            (change.lease, change.retry_at) = (None, is_same.then_some(retry_at));
        }
        Ok(())
    }

    async fn queue_again(&self, objects: &[ObjectRef]) -> AppResult<usize> {
        let mut tables = self.tables.lock();
        let mut queued = 0;
        for object in objects {
            if !tables.changes.contains_key(object) {
                let change = Change::new(false, DateTime::UNIX_EPOCH);
                tables.changes.insert(object.clone(), change);
                tables.delivered.remove(object);
                queued += 1;
            }
        }
        Ok(queued)
    }

    async fn objects(
        &self,
        kind: ObjectType,
        after: Option<&str>,
        limit: usize,
    ) -> AppResult<Vec<String>> {
        let mut ids: BTreeSet<_> = self.stored(kind).into_iter().collect();
        let tables = self.tables.lock();
        let delivered = tables.delivered.keys();
        let delivered = delivered.filter(|object| object.kind == kind);
        ids.extend(delivered.map(|object| object.id.clone()));
        let is_later = |id: &String| after.is_none_or(|after| id.as_str() > after);
        Ok(ids.into_iter().filter(is_later).take(limit).collect())
    }

    async fn queued(&self, objects: &[ObjectRef]) -> AppResult<Vec<ObjectRef>> {
        let tables = self.tables.lock();
        let queued = objects
            .iter()
            .filter(|object| tables.changes.contains_key(object));
        Ok(queued.cloned().collect())
    }

    async fn waiting(&self) -> AppResult<Waiting> {
        let tables = self.tables.lock();
        let all = tables.changes.values();
        let changes = all.clone().filter(|change| change.is_change);
        let count = changes.clone().count() as u64;
        Ok(Waiting {
            changes: count,
            again: tables.changes.len() as u64 - count,
            oldest_change: changes.map(|change| change.changed_at).min(),
            attempts: all.map(|change| change.attempts).max().unwrap_or_default(),
        })
    }

    async fn comparison_turn(&self) -> AppResult<Option<Turn>> {
        let turn = self.turn.clone().try_lock_owned().ok();
        Ok(turn.map(|turn| Box::new(turn) as Turn))
    }
}
