//! Keeps the relationship graph in step with the stored rows
//! (relationship-permissions spec).
//!
//! A delivery starts from the current rows, so the order of changes does not matter and
//! it can be repeated. What it is about to write is remembered before it is sent, so
//! that a crash leaves no relationship that nobody knows of. Whether all of that is there
//! is known only at the end, so the attempt after a crash writes everything again.

use crate::error::AppResult;
use crate::ports::access_changes::{AccessChanges, Claim, Known, Waiting};
use crate::ports::relationships::{
    MAX_ITEMS, Operation, RelationshipBatch, RelationshipError, Relationships,
};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::access_rows::AccessRows;
use chrono::{DateTime, Duration, Utc};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship, Subject};
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::slice::from_ref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::{Instant, sleep};

/// Longer than any single call takes. It starts again with every batch.
const LEASE: Duration = Duration::seconds(30);
const FIRST_RETRY: Duration = Duration::seconds(1);
const SLOWEST_RETRY: Duration = Duration::minutes(5);
/// A change that waits longer needs a look by an operator.
const LATE: Duration = Duration::minutes(5);
/// Between two looks at an object that another relay delivers.
const SHORT_WAIT: std::time::Duration = std::time::Duration::from_millis(50);
const PAGE: usize = 500;
/// So many objects in a row that cannot be looked up do not end a comparison.
const FAILURES_PASSED_OVER: u32 = 4;

pub struct AccessSync {
    pub changes: Arc<dyn AccessChanges>,
    pub rows: AccessRows,
    pub relationships: Arc<dyn Relationships>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub state: SyncState,
}

#[derive(Default)]
pub struct SyncState {
    /// How many relationships were refused since the last report.
    refused: AtomicU64,
    /// Until when there is no use in trying, because the service client is refused.
    paused_until: Mutex<Option<DateTime<Utc>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing is due.
    Idle,
    Delivered,
    /// The graph cannot be reached or used. Another object would do no better now.
    Stopped,
    /// This object cannot be delivered now, others may be.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub waiting: Waiting,
    /// How long the oldest change of access has waited.
    pub oldest_change: Duration,
    pub refused: u64,
}

impl SyncReport {
    pub fn is_late(&self) -> bool {
        self.oldest_change > LATE
    }
}

/// How one delivery ended without an error.
enum Sent {
    /// What the graph has now.
    All(BTreeSet<Relationship>),
    /// Another relay has the object.
    LeaseLost,
}

/// Queues every object, behind changes of access, and returns how many were not queued
/// already. It can be repeated and interrupted at any time.
pub async fn queue_everything(changes: &dyn AccessChanges) -> AppResult<usize> {
    let mut queued = 0;
    for kind in ObjectType::ALL {
        let mut page = objects_after(changes, kind, None).await?;
        while let Some(last) = page.last() {
            queued += changes.queue_again(&page).await?;
            page = objects_after(changes, kind, Some(&last.id)).await?;
        }
    }
    Ok(queued)
}

/// The next objects of a type after an id, none after the last.
pub(crate) async fn objects_after(
    changes: &dyn AccessChanges,
    kind: ObjectType,
    after: Option<&str>,
) -> AppResult<Vec<ObjectRef>> {
    let ids = changes.objects(kind, after, PAGE).await?;
    let objects = ids.into_iter().map(|id| ObjectRef::new(kind, id));
    Ok(objects.collect())
}

/// What turns `before` into `wanted`. Removals come first, so that nobody keeps access
/// longer than needed.
fn operations(before: &Known, wanted: &BTreeSet<Relationship>) -> Vec<(Operation, Relationship)> {
    let is_there =
        |known: &Relationship| before.is_confirmed && before.relationships.contains(known);
    let deletes = before.relationships.difference(wanted).cloned();
    let writes = wanted.iter().filter(|known| !is_there(known)).cloned();
    let deletes = deletes.map(|relationship| (Operation::Delete, relationship));
    let writes = writes.map(|relationship| (Operation::Write, relationship));
    deletes.chain(writes).collect()
}

fn batch(operations: &[(Operation, Relationship)]) -> RelationshipBatch {
    let all = |wanted: Operation| {
        let chosen = operations.iter().filter(|(kind, _)| *kind == wanted);
        chosen.map(|(_, known)| known.clone()).collect()
    };
    RelationshipBatch {
        writes: all(Operation::Write),
        deletes: all(Operation::Delete),
    }
}

/// Takes out the operation that the service named: the `index`-th of its kind.
fn take_refused(
    operations: &mut Vec<(Operation, Relationship)>,
    operation: Operation,
    index: usize,
) -> Option<Relationship> {
    let mut of_kind = operations
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| *kind == operation);
    let (at, _) = of_kind.nth(index)?;
    Some(operations.remove(at).1)
}

/// Without an answer it may work again soon. After a refusal somebody has to act.
fn retry_after(attempts: u32, error: Option<&RelationshipError>) -> Duration {
    if !matches!(error, None | Some(RelationshipError::Unavailable(_))) {
        return SLOWEST_RETRY;
    }
    let doublings = attempts.saturating_sub(1).min(16);
    (FIRST_RETRY * (1 << doublings)).min(SLOWEST_RETRY)
}

impl AccessSync {
    /// Delivers until nothing is due or the graph stops answering. Returns how many
    /// objects were delivered.
    pub async fn deliver_waiting(&self) -> AppResult<usize> {
        let mut delivered = 0;
        loop {
            match self.deliver_next().await? {
                Step::Delivered => delivered += 1,
                Step::Failed => {}
                Step::Idle | Step::Stopped => return Ok(delivered),
            }
        }
    }

    pub async fn deliver_next(&self) -> AppResult<Step> {
        let now = self.clock.now();
        if self.is_paused(now) {
            return Ok(Step::Idle);
        }
        let token = self.ids.new_id();
        let claim = self.changes.claim(&token, now, now + LEASE).await?;
        self.attempt(claim).await
    }

    /// Tries once to deliver what is queued for one object, or waits for the relay that is
    /// at it, until then at most. Returns whether nothing is queued any more.
    pub async fn deliver_object(&self, object: &ObjectRef, until: Instant) -> AppResult<bool> {
        while Instant::now() < until {
            if self.changes.queued(from_ref(object)).await?.is_empty() {
                return Ok(true);
            }
            let now = self.clock.now();
            if self.is_paused(now) {
                return Ok(false);
            }
            let (token, end) = (self.ids.new_id(), now + LEASE);
            let claim = self.changes.claim_object(object, &token, now, end);
            match self.attempt(claim.await?).await? {
                Step::Delivered => {}
                Step::Idle => sleep(SHORT_WAIT).await,
                Step::Stopped | Step::Failed => return Ok(false),
            }
        }
        // The last attempt may have succeeded after that time.
        Ok(self.changes.queued(from_ref(object)).await?.is_empty())
    }

    fn is_paused(&self, now: DateTime<Utc>) -> bool {
        self.state.paused_until.lock().is_some_and(|end| now < end)
    }

    async fn attempt(&self, claim: Option<Claim>) -> AppResult<Step> {
        let Some(claim) = claim else {
            return Ok(Step::Idle);
        };
        match self.deliver(&claim).await {
            Ok(()) => Ok(Step::Delivered),
            Err(error) => self.postpone(&claim, &error).await,
        }
    }

    async fn deliver(&self, claim: &Claim) -> anyhow::Result<()> {
        let wanted = self.rows.relationships(&claim.object).await?;
        let known = self.changes.delivered(&claim.object).await?;
        let before = match known {
            Some(known) => known,
            None => Known {
                relationships: self.relationships.of_object(&claim.object).await?,
                is_confirmed: true,
            },
        };
        if let Sent::All(delivered) = self.send(claim, &before, wanted).await? {
            let now = self.clock.now();
            self.changes.finish(claim, &delivered, now).await?;
        }
        Ok(())
    }

    async fn send(
        &self,
        claim: &Claim,
        before: &Known,
        mut wanted: BTreeSet<Relationship>,
    ) -> anyhow::Result<Sent> {
        let possible: BTreeSet<_> = before.relationships.union(&wanted).cloned().collect();
        for chunk in operations(before, &wanted).chunks(MAX_ITEMS) {
            let mut left = chunk.to_vec();
            while !left.is_empty() {
                let until = self.clock.now() + LEASE;
                if !self.changes.remember(claim, &possible, until).await? {
                    return Ok(Sent::LeaseLost);
                }
                let Some(refused) = self.send_batch(&mut left).await? else {
                    break;
                };
                if wanted.remove(&refused) {
                    self.report_refused(&refused);
                }
            }
        }
        Ok(Sent::All(wanted))
    }

    /// Sends all of `left`, or takes out one that names nobody the service knows and
    /// returns it. The service has then done nothing.
    async fn send_batch(
        &self,
        left: &mut Vec<(Operation, Relationship)>,
    ) -> anyhow::Result<Option<Relationship>> {
        let Err(error) = self.relationships.write(&batch(left)).await else {
            return Ok(None);
        };
        let refused = match &error {
            RelationshipError::RefusedOperation {
                operation,
                index,
                is_unknown_user: true,
                ..
            } => take_refused(left, *operation, *index),
            _ => None,
        };
        refused.map(Some).ok_or_else(|| error.into())
    }

    fn report_refused(&self, refused: &Relationship) {
        self.state.refused.fetch_add(1, Ordering::Relaxed);
        if let Subject::User(role, user) = &refused.subject {
            tracing::warn!(
                object_type = refused.object.kind.as_str(),
                object = refused.object.id,
                user = user.as_str(),
                role = role.as_str(),
                "access is not delivered: the identity service has no such account"
            );
        }
    }

    async fn postpone(&self, claim: &Claim, error: &anyhow::Error) -> AppResult<Step> {
        let cause = error.downcast_ref::<RelationshipError>();
        let retry_at = self.clock.now() + retry_after(claim.attempts, cause);
        let reason = format!("{error:#}");
        self.changes.postpone(claim, retry_at, &reason).await?;
        if let Some(RelationshipError::Unavailable(_)) = cause {
            // The report tells when it lasts. One line for each object would be many.
            tracing::debug!(object = claim.object.id, reason, "access is not delivered");
            return Ok(Step::Stopped);
        }
        tracing::error!(
            object_type = claim.object.kind.as_str(),
            object = claim.object.id,
            attempts = claim.attempts,
            reason,
            "access cannot be delivered"
        );
        let is_about_the_object = matches!(
            cause,
            None | Some(
                RelationshipError::Rejected(_) | RelationshipError::RefusedOperation { .. }
            )
        );
        if is_about_the_object {
            return Ok(Step::Failed);
        }
        *self.state.paused_until.lock() = Some(retry_at);
        Ok(Step::Stopped)
    }

    /// Looks every object up in the graph and queues those that differ from the rows and
    /// are not queued. Returns how many. Only one process does it at a time.
    pub async fn compare(&self) -> AppResult<usize> {
        let Some(_turn) = self.changes.comparison_turn().await? else {
            return Ok(0);
        };
        let mut different = 0;
        let mut failures = 0;
        for kind in ObjectType::ALL {
            let mut page = objects_after(&*self.changes, kind, None).await?;
            while let Some(last) = page.last() {
                different += self.compare_page(&page, &mut failures).await?;
                page = objects_after(&*self.changes, kind, Some(&last.id)).await?;
            }
        }
        Ok(different)
    }

    /// Passes over an object that cannot be compared, until too many follow each other.
    async fn compare_page(&self, page: &[ObjectRef], failures: &mut u32) -> AppResult<usize> {
        let mut different = 0;
        for object in page {
            match self.queue_if_different(object).await {
                Ok(is_queued) => {
                    different += usize::from(is_queued);
                    *failures = 0;
                }
                Err(_) if *failures < FAILURES_PASSED_OVER => *failures += 1,
                Err(error) => return Err(error),
            }
        }
        Ok(different)
    }

    async fn queue_if_different(&self, object: &ObjectRef) -> AppResult<bool> {
        // A delivery may come between the two reads, so a difference is looked at twice.
        if !self.is_different(object).await? || !self.is_different(object).await? {
            return Ok(false);
        }
        let is_queued = self.changes.queue_again(from_ref(object)).await? > 0;
        if is_queued {
            tracing::warn!(
                object_type = object.kind.as_str(),
                object = object.id,
                "relationships differ from the stored access"
            );
        }
        Ok(is_queued)
    }

    async fn is_different(&self, object: &ObjectRef) -> AppResult<bool> {
        let actual = self.relationships.of_object(object).await;
        let actual = actual.map_err(anyhow::Error::from)?;
        Ok(actual != self.rows.relationships(object).await?)
    }

    /// The state of the queue, and what was refused since the last report.
    pub async fn report(&self) -> AppResult<SyncReport> {
        let waiting = self.changes.waiting().await?;
        let since = waiting.oldest_change;
        let oldest_change = since.map(|since| self.clock.now() - since);
        Ok(SyncReport {
            waiting,
            oldest_change: oldest_change.unwrap_or_default().max(Duration::zero()),
            refused: self.state.refused.swap(0, Ordering::Relaxed),
        })
    }
}
