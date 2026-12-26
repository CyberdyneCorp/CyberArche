//! What the relationship graph decided in the last seconds (relationship-permissions spec,
//! design D-6). A process keeps it only while it is told of changes in the others.

use crate::ports::relationships::{Check, Decision};
use cyberarche_domain::ids::{UserId, WorkspaceId};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

/// How long a decision counts, from before the graph was asked.
const LIFETIME: Duration = Duration::from_secs(5);
/// After a change of access in a workspace nothing new is kept for it for so long. A check
/// takes no longer, so none that began on the old graph is kept.
const QUIET: Duration = Duration::from_secs(3);
const CAPACITY: usize = 100_000;

type OfUsers = HashMap<UserId, HashMap<Check, Remembered>>;

#[derive(Debug, Clone, Copy)]
struct Remembered {
    decision: Decision,
    until: Instant,
}

/// Decisions by the workspace of the item that they were made for. A folder of another
/// workspace that contains the item is remembered with the item, and a change of that
/// folder names both workspaces.
#[derive(Default)]
pub struct DecisionCache(Mutex<State>);

#[derive(Default)]
struct State {
    /// Whether changes in other processes are heard of. Otherwise nothing is kept.
    is_informed: bool,
    /// How often something was dropped.
    drops: u64,
    /// Until when nothing is kept for a workspace.
    quiet: HashMap<WorkspaceId, Instant>,
    decisions: HashMap<WorkspaceId, OfUsers>,
    count: usize,
}

/// When a decision began, before anything was read for it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Beginning {
    at: Instant,
    drops: u64,
}

fn count(users: &OfUsers) -> usize {
    users.values().map(HashMap::len).sum()
}

impl State {
    fn clear(&mut self) {
        self.decisions.clear();
        self.count = 0;
    }

    /// Makes room at the limit: without what is too old, or without everything if that
    /// is not enough. So this happens at most once in half as many insertions.
    fn make_room(&mut self, now: Instant) {
        if self.count < CAPACITY {
            return;
        }
        for users in self.decisions.values_mut() {
            for checks in users.values_mut() {
                checks.retain(|_, remembered| now < remembered.until);
            }
            users.retain(|_, checks| !checks.is_empty());
        }
        self.decisions.retain(|_, users| !users.is_empty());
        self.count = self.decisions.values().map(count).sum();
        if self.count > CAPACITY / 2 {
            self.clear();
        }
    }
}

impl DecisionCache {
    pub(super) fn begin(&self) -> Beginning {
        Beginning {
            at: Instant::now(),
            drops: self.0.lock().drops,
        }
    }

    pub(super) fn find(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
        check: &Check,
    ) -> Option<Decision> {
        let state = self.0.lock();
        let remembered = state.decisions.get(workspace)?.get(user)?.get(check)?;
        (Instant::now() < remembered.until).then_some(remembered.decision)
    }

    /// Keeps the answers to a decision that began then, unless access changed since or a
    /// little before. A missing answer is never kept.
    pub(super) fn keep<'a>(
        &self,
        began: Beginning,
        user: &UserId,
        answers: impl Iterator<Item = (&'a WorkspaceId, &'a Check, Decision)>,
    ) {
        let now = Instant::now();
        let until = began.at + LIFETIME;
        let mut state = self.0.lock();
        if !state.is_informed || state.drops != began.drops || until <= now {
            return;
        }
        for (workspace, check, decision) in answers {
            let is_quiet = state.quiet.get(workspace).is_some_and(|end| now < *end);
            if is_quiet || decision == Decision::NoAnswer {
                continue;
            }
            state.make_room(now);
            let users = state.decisions.entry(workspace.clone()).or_default();
            let checks = users.entry(user.clone()).or_default();
            let remembered = Remembered { decision, until };
            let is_new = checks.insert(check.clone(), remembered).is_none();
            state.count += usize::from(is_new);
        }
    }

    /// Forgets everything about these workspaces, because access in them changed.
    pub(super) fn forget(&self, workspaces: &[WorkspaceId]) {
        let now = Instant::now();
        let mut state = self.0.lock();
        state.drops += 1;
        state.quiet.retain(|_, end| now < *end);
        for workspace in workspaces {
            state.quiet.insert(workspace.clone(), now + QUIET);
            let forgotten = state.decisions.remove(workspace);
            state.count -= forgotten.as_ref().map_or(0, count);
        }
    }

    /// Whether this process hears of changes in the others from now on. It may have missed
    /// some, so nothing from before counts any more.
    pub(super) fn set_informed(&self, is_informed: bool) {
        let mut state = self.0.lock();
        state.is_informed = is_informed;
        state.drops += 1;
        state.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyberarche_domain::ids::DocumentId;
    use cyberarche_domain::relationships::Permission;
    use tokio::time::advance;

    const SECOND: Duration = Duration::from_secs(1);

    fn check(id: &str) -> Check {
        Check::on(&DocumentId::from(id), Permission::Read)
    }

    fn informed() -> DecisionCache {
        let cache = DecisionCache::default();
        cache.set_informed(true);
        cache
    }

    impl DecisionCache {
        fn keep_one(&self, began: Beginning, workspace: &str, id: &str, decision: Decision) {
            let (workspace, check) = (workspace.into(), check(id));
            let answers = [(&workspace, &check, decision)];
            self.keep(began, &"ana".into(), answers.into_iter());
        }

        fn has(&self, workspace: &str, id: &str) -> Option<Decision> {
            self.find(&workspace.into(), &"ana".into(), &check(id))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn allow_and_deny_count_for_5_seconds_from_the_question_on() {
        let cache = informed();
        let began = cache.begin();
        advance(SECOND).await;
        cache.keep_one(began, "ws", "a", Decision::Allowed);
        cache.keep_one(began, "ws", "b", Decision::Denied);
        cache.keep_one(began, "ws", "c", Decision::NoAnswer);
        advance(SECOND * 4 - Duration::from_millis(1)).await;
        assert_eq!(cache.has("ws", "a"), Some(Decision::Allowed));
        assert_eq!(cache.has("ws", "b"), Some(Decision::Denied));
        assert_eq!(cache.has("ws", "c"), None);
        assert_eq!(
            cache.find(&"ws".into(), &"bo".into(), &check("a")),
            None,
            "of another person"
        );
        advance(Duration::from_millis(1)).await;
        assert_eq!(cache.has("ws", "a"), None);
        // An answer that took longer is too old at once.
        cache.keep_one(began, "ws", "a", Decision::Allowed);
        assert_eq!(cache.has("ws", "a"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_forgets_its_workspaces_and_keeps_nothing_new_for_3_seconds() {
        let cache = informed();
        for workspace in ["one", "two", "three"] {
            cache.keep_one(cache.begin(), workspace, "d", Decision::Allowed);
        }
        cache.forget(&["one".into(), "two".into()]);
        assert_eq!(cache.has("one", "d"), None);
        assert_eq!(cache.has("two", "d"), None);
        assert_eq!(cache.has("three", "d"), Some(Decision::Allowed));

        advance(SECOND * 3 - Duration::from_millis(1)).await;
        cache.keep_one(cache.begin(), "one", "d", Decision::Allowed);
        cache.keep_one(cache.begin(), "three", "e", Decision::Allowed);
        assert_eq!(cache.has("one", "d"), None);
        assert_eq!(cache.has("three", "e"), Some(Decision::Allowed));
        advance(Duration::from_millis(1)).await;
        cache.keep_one(cache.begin(), "one", "d", Decision::Denied);
        assert_eq!(cache.has("one", "d"), Some(Decision::Denied));
        assert_eq!(cache.0.lock().count, 3);
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_that_was_under_way_during_a_change_is_not_kept() {
        let cache = informed();
        let began = cache.begin();
        cache.forget(&["ws".into()]);
        // Also after the quiet time.
        advance(SECOND * 4).await;
        cache.keep_one(began, "ws", "d", Decision::Allowed);
        assert_eq!(cache.has("ws", "d"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_kept_without_news_of_changes() {
        let cache = DecisionCache::default();
        cache.keep_one(cache.begin(), "ws", "d", Decision::Allowed);
        assert_eq!(cache.has("ws", "d"), None);
        cache.set_informed(true);
        let began = cache.begin();
        cache.keep_one(began, "ws", "d", Decision::Allowed);
        assert_eq!(cache.has("ws", "d"), Some(Decision::Allowed));
        cache.set_informed(false);
        assert_eq!(cache.has("ws", "d"), None);
        cache.keep_one(cache.begin(), "ws", "d", Decision::Allowed);
        assert_eq!(cache.has("ws", "d"), None);
        // The news came back while an answer was under way.
        cache.set_informed(true);
        cache.keep_one(began, "ws", "d", Decision::Allowed);
        assert_eq!(cache.has("ws", "d"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn there_is_a_limit_and_old_decisions_go_first() {
        let cache = informed();
        let fill = |name: &str, count: usize| {
            for number in 0..count {
                let id = format!("{name}{number}");
                cache.keep_one(cache.begin(), "ws", &id, Decision::Denied);
            }
        };
        fill("old", CAPACITY - 10);
        advance(SECOND * 5).await;
        fill("new", 20);
        assert_eq!(cache.0.lock().count, 20);
        fill("more", CAPACITY);
        assert!(cache.0.lock().count <= CAPACITY);
        let last = format!("more{}", CAPACITY - 1);
        assert_eq!(cache.has("ws", &last), Some(Decision::Denied));
        let state = cache.0.lock();
        assert_eq!(
            state.count,
            state.decisions.values().map(count).sum::<usize>()
        );
    }
}
