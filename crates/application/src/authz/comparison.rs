//! Asks the relationship graph what it would have decided, after the local rules did
//! (relationship-permissions spec). Requests only leave a note of their decision here, so
//! a slow or failing graph changes neither their answers nor how long they take.

use super::both::{BothRules, Difference, Verdict, Way, as_asked};
use super::graph::Item;
use crate::error::AppResult;
use crate::kernel::CallerContext;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, Permission};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, sleep_until};
use uuid::Uuid;

/// So many objects can wait to be compared. More are not, so that notes take little memory
/// however slow the graph is.
const ROOM: u32 = 10_000;
/// By then the changes of a request are usually delivered.
const SECOND_LOOK: Duration = Duration::from_secs(3);
/// The time within which 95 % of single checks have to be answered before switching.
const FAST: Duration = Duration::from_millis(50);
/// When everything is different, the first ones tell enough.
const LINES_PER_REPORT: u64 = 100;

/// A decision of the local rules about one object or a list.
struct Note {
    caller: CallerContext,
    wanted: Vec<Permission>,
    decided: Vec<(Item, Option<Role>)>,
    _room: OwnedSemaphorePermit,
}

struct Suspicion {
    note: Note,
    due: Instant,
}

/// Its room is limited by the permits that the entries hold.
struct Queue<T> {
    sender: UnboundedSender<T>,
    receiver: tokio::sync::Mutex<UnboundedReceiver<T>>,
}

impl<T> Queue<T> {
    fn new() -> Self {
        let (sender, receiver) = unbounded_channel();
        Self {
            sender,
            receiver: receiver.into(),
        }
    }

    fn push(&self, entry: T) {
        // The receiver is dropped only together with the sender.
        let _ = self.sender.send(entry);
    }

    async fn next(&self) -> Option<T> {
        self.receiver.lock().await.recv().await
    }
}

/// What came of the decisions since the last report. A list counts as one, and every
/// decision in one of the first five.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComparisonReport {
    pub equal: u64,
    pub different: u64,
    pub no_answer: u64,
    /// They differed, but access was changing or could not be read again.
    pub unsettled: u64,
    /// Not compared, because too many were waiting.
    pub dropped: u64,
    /// Decisions about one object that the graph answered, and how many of them fast.
    pub single: u64,
    pub single_fast: u64,
    /// The longest time that the graph took for any decision.
    pub slowest: Duration,
    /// The objects on which the decisions of `different` differed. The first 100 are logged.
    pub differences: u64,
}

impl ComparisonReport {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub struct AccessComparison {
    both: BothRules,
    /// How many of 100 decisions are compared, besides all of requests for changes.
    percent: u8,
    room: Arc<Semaphore>,
    notes: Queue<Note>,
    suspicions: Queue<Suspicion>,
    report: Mutex<ComparisonReport>,
}

impl AccessComparison {
    pub fn new(both: BothRules, percent: u8) -> Self {
        Self {
            both,
            percent,
            room: Arc::new(Semaphore::new(ROOM as usize)),
            notes: Queue::new(),
            suspicions: Queue::new(),
            report: Mutex::default(),
        }
    }

    /// Takes part of the decisions. It never waits.
    pub(super) fn note(
        &self,
        caller: &CallerContext,
        wanted: &[Permission],
        decided: impl FnOnce() -> Vec<(Item, Option<Role>)>,
    ) {
        if !caller.is_changing && !self.is_chosen() {
            return;
        }
        let decided = decided();
        if decided.is_empty() {
            return;
        }
        let size = u32::try_from(decided.len()).unwrap_or(ROOM).min(ROOM);
        let Ok(room) = self.room.clone().try_acquire_many_owned(size) else {
            self.report.lock().dropped += 1;
            return;
        };
        self.notes.push(Note {
            caller: caller.clone(),
            wanted: wanted.to_vec(),
            decided,
            _room: room,
        });
    }

    fn is_chosen(&self) -> bool {
        // The last bits of a random UUID are random.
        Uuid::new_v4().as_u128() % 100 < u128::from(self.percent)
    }

    /// Compares what requests note, forever. Several may run at the same time.
    pub async fn compare_notes(&self) {
        while let Some(note) = self.notes.next().await {
            self.compare(note).await;
        }
    }

    /// Looks again at what differed, forever.
    pub async fn look_again(&self) {
        while let Some(Suspicion { note, due }) = self.suspicions.next().await {
            sleep_until(due).await;
            self.settle(note).await;
        }
    }

    /// What was counted since the last call.
    pub fn take_report(&self) -> ComparisonReport {
        std::mem::take(&mut *self.report.lock())
    }

    async fn compare(&self, note: Note) {
        let items: Vec<_> = note.decided.iter().map(|(item, _)| item.clone()).collect();
        let started = Instant::now();
        let graph = self.both.graph();
        let levels = graph.levels(&note.caller.user_id, &items, &note.wanted, None);
        let levels = match levels.await {
            Ok(levels) => levels,
            Err(error) => return self.count(Err(error)),
        };
        let took = started.elapsed();
        let mut is_answered = true;
        let mut is_equal = true;
        for ((_, role), level) in note.decided.iter().zip(levels) {
            match level.role() {
                Ok(graph) => is_equal &= graph == as_asked(*role, &note.wanted),
                Err(_) => is_answered = false,
            }
        }
        if is_answered {
            self.count_time(items.len(), took);
        }
        if !is_equal {
            let due = Instant::now() + SECOND_LOOK;
            return self.suspicions.push(Suspicion { note, due });
        }
        let mut report = self.report.lock();
        match is_answered {
            true => report.equal += 1,
            false => report.no_answer += 1,
        }
    }

    fn count_time(&self, objects: usize, took: Duration) {
        let mut report = self.report.lock();
        report.slowest = report.slowest.max(took);
        if objects == 1 {
            report.single += 1;
            report.single_fast += u64::from(took <= FAST);
        }
    }

    async fn settle(&self, note: Note) {
        let objects = note.decided.iter().map(|(item, _)| item.object.clone());
        let objects: Vec<_> = objects.collect();
        let way = Way::List;
        let settled = self.both.settle(&note.caller, &objects, &note.wanted, way);
        let settled = settled.await;
        if let Ok(verdict) = &settled {
            for difference in &verdict.differences {
                self.log(&note.caller, difference);
            }
        }
        self.count(settled);
    }

    fn count(&self, settled: AppResult<Verdict>) {
        let mut report = self.report.lock();
        match settled {
            Err(error) => {
                report.unsettled += 1;
                tracing::error!(error = format!("{error:#}"), "access cannot be compared");
            }
            Ok(verdict) if !verdict.differences.is_empty() => report.different += 1,
            Ok(verdict) if !verdict.unanswered.is_empty() => report.no_answer += 1,
            Ok(verdict) if !verdict.unsettled.is_empty() => report.unsettled += 1,
            Ok(_) => report.equal += 1,
        }
    }

    fn log(&self, caller: &CallerContext, difference: &Difference) {
        {
            let mut report = self.report.lock();
            report.differences += 1;
            if report.differences > LINES_PER_REPORT {
                return;
            }
        }
        let Difference {
            object: ObjectRef { kind, id },
            local,
            graph,
            ..
        } = difference;
        tracing::warn!(
            object_type = kind.as_str(),
            object = id,
            user = caller.user_id.as_str(),
            local = role_name(*local),
            graph = role_name(*graph),
            sources = difference.sources(),
            "access decisions differ"
        );
    }
}

fn role_name(role: Option<Role>) -> &'static str {
    role.map_or("none", Role::as_str)
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ObjectRef { kind, id } = &self.object;
        let (local, graph) = (role_name(self.local), role_name(self.graph));
        let kind = kind.as_str();
        write!(f, "{kind} {id}: {local} by the rows ({}), ", self.sources())?;
        write!(f, "{graph} by the relationships")
    }
}

impl Difference {
    /// The sources as text, such as "viewer of workspace w-1, editor of folder f-2".
    pub fn sources(&self) -> String {
        let sources = self.sources.iter().map(|(role, on)| {
            let (role, kind) = (role.as_str(), on.kind.as_str());
            format!("{role} of {kind} {}", on.id)
        });
        sources.collect::<Vec<_>>().join(", ")
    }
}
