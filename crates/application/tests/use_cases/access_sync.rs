//! The relay between the stored access and the relationship graph
//! (relationship-permissions spec). Its behaviour on PostgreSQL is tested in the
//! postgres crate.

use async_trait::async_trait;
use chrono::Duration;
use cyberarche_application::authz::AccessNews;
use cyberarche_application::memory::{
    FixedClock, MemoryAccessChanges, MemoryBus, MemoryDocuments, MemoryFolders, MemoryMemberships,
    MemoryRelationships, MemoryTeamspaces, MemoryWorkspaces, SequentialIds,
};
use cyberarche_application::ports::access_changes::AccessChanges;
use cyberarche_application::ports::relationships::{
    Check, Decision, Operation, RelationshipBatch, RelationshipError, RelationshipResult,
    Relationships,
};
use cyberarche_application::ports::repositories::{MembershipRepository, WorkspaceRepository};
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::access_delivery::AccessDelivery;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_application::use_cases::access_sync::{
    AccessSync, Step, SyncState, queue_everything,
};
use cyberarche_domain::ids::{UserId, WorkspaceId};
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use cyberarche_domain::workspaces::Workspace;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

type Writes = Vec<(usize, usize)>;

/// The in-memory graph, which can be made to refuse everything.
#[derive(Default)]
struct Graph {
    inner: MemoryRelationships,
    failure: Mutex<Option<RelationshipError>>,
    /// Not an id that an account can have, so it is refused in deletes too.
    impossible: Option<UserId>,
    /// How long a batch takes.
    delay: Mutex<std::time::Duration>,
    /// The numbers of writes and deletes of each batch.
    batches: Mutex<Writes>,
}

impl Graph {
    fn fail(&self, error: impl Into<Option<RelationshipError>>) {
        *self.failure.lock().unwrap() = error.into();
    }

    fn check_failure(&self) -> RelationshipResult<()> {
        self.failure.lock().unwrap().clone().map_or(Ok(()), Err)
    }

    fn check_ids(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        let lists = [
            (Operation::Write, &batch.writes),
            (Operation::Delete, &batch.deletes),
        ];
        for (operation, list) in lists {
            let is_wrong = |known: &Relationship| {
                let id = self.impossible.as_ref().map(UserId::as_str);
                id == Some(known.subject().1)
            };
            if let Some(index) = list.iter().position(is_wrong) {
                return Err(RelationshipError::RefusedOperation {
                    operation,
                    index,
                    is_unknown_user: true,
                    reason: "Invalid user identifier".into(),
                });
            }
        }
        Ok(())
    }

    fn batches(&self) -> Writes {
        std::mem::take(&mut self.batches.lock().unwrap())
    }
}

#[async_trait]
impl Relationships for Graph {
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        let size = (batch.writes.len(), batch.deletes.len());
        self.batches.lock().unwrap().push(size);
        let delay = *self.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        self.check_failure()?;
        self.check_ids(batch)?;
        self.inner.write(batch).await
    }

    async fn check_bulk(&self, _: &UserId, _: &[Check]) -> RelationshipResult<Vec<Decision>> {
        unreachable!("the relay asks for no decisions")
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        self.check_failure()?;
        self.inner.of_object(object).await
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        self.inner.read_model().await
    }

    async fn write_model(&self, model: &RelationshipModel) -> RelationshipResult<()> {
        self.inner.write_model(model).await
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        self.inner.missing_scopes().await
    }
}

struct Relay {
    sync: Arc<AccessSync>,
    changes: Arc<MemoryAccessChanges>,
    memberships: Arc<MemoryMemberships>,
    graph: Arc<Graph>,
    clock: Arc<FixedClock>,
    news: Arc<AccessNews>,
}

fn workspace() -> ObjectRef {
    ObjectRef::new(ObjectType::Workspace, "ws-1")
}

fn role(user: &str, role: Role) -> Relationship {
    Relationship::role(workspace(), role, &user.into())
}

impl Relay {
    /// With the workspace "ws-1".
    async fn new(accounts: Option<&[&str]>) -> Self {
        Self::refusing(accounts, None).await
    }

    async fn refusing(accounts: Option<&[&str]>, impossible: Option<&str>) -> Self {
        let clock = Arc::new(FixedClock::default());
        let workspaces = Arc::new(MemoryWorkspaces::default());
        let stored = Workspace {
            id: "ws-1".into(),
            tenant_id: "acme".into(),
            name: "WS".into(),
            created_by: "ana".into(),
            created_at: clock.now(),
            rag_project_slug: None,
        };
        workspaces.add(&stored).await.unwrap();
        let teamspaces = Arc::new(MemoryTeamspaces::default());
        let documents = Arc::new(MemoryDocuments::default());
        let folders = Arc::new(MemoryFolders::of(documents.clone()));
        let memberships = Arc::new(MemoryMemberships::default());
        let changes = Arc::new(MemoryAccessChanges::of(
            workspaces,
            teamspaces.clone(),
            folders.clone(),
            documents.clone(),
        ));
        let accounts = accounts.map(|users| users.iter().map(|user| UserId::from(*user)));
        let graph = Arc::new(Graph {
            inner: accounts.map_or_else(
                MemoryRelationships::default,
                MemoryRelationships::with_accounts,
            ),
            impossible: impossible.map(UserId::from),
            ..Graph::default()
        });
        graph.write_model(access_model()).await.unwrap();
        let sync = Arc::new(AccessSync {
            changes: changes.clone(),
            rows: AccessRows {
                memberships: memberships.clone(),
                teamspaces,
                folders,
                documents,
            },
            relationships: graph.clone(),
            clock: clock.clone(),
            ids: Arc::new(SequentialIds::default()),
            state: SyncState::default(),
        });
        Self {
            sync,
            changes,
            memberships,
            graph,
            clock,
            news: Arc::new(AccessNews::new("here".into(), Arc::<MemoryBus>::default())),
        }
    }

    async fn give(&self, user: &str, role: Role) {
        let membership = WorkspaceMembership {
            workspace_id: "ws-1".into(),
            user_id: user.into(),
            role,
            granted_at: self.clock.now(),
        };
        let given = self.memberships.add_workspace_member(&membership).await;
        given.unwrap();
        self.changes.queue(workspace(), self.clock.now());
    }

    async fn step(&self) -> Step {
        self.sync.deliver_next().await.unwrap()
    }

    async fn stored(&self) -> BTreeSet<Relationship> {
        self.graph.inner.of_object(&workspace()).await.unwrap()
    }
}

#[tokio::test]
async fn a_change_is_delivered_and_then_leaves_the_queue() {
    let relay = Relay::new(None).await;
    assert_eq!(relay.step().await, Step::Idle);
    relay.give("ana", Role::Owner).await;
    relay.give("bo", Role::Viewer).await;
    assert_eq!(relay.step().await, Step::Delivered);
    let both = [role("ana", Role::Owner), role("bo", Role::Viewer)];
    assert_eq!(relay.stored().await, both.into());

    relay.give("bo", Role::Editor).await;
    assert_eq!(relay.sync.deliver_waiting().await.unwrap(), 1);
    let changed = [role("ana", Role::Owner), role("bo", Role::Editor)];
    assert_eq!(relay.stored().await, changed.into());
    // The removal and the new role go together.
    assert_eq!(relay.graph.batches(), [(2, 0), (1, 1)]);

    // Nothing is sent when the relationships stay the same.
    relay.give("bo", Role::Editor).await;
    assert_eq!(relay.step().await, Step::Delivered);
    assert_eq!(relay.graph.batches(), []);
    assert_eq!(relay.step().await, Step::Idle);
}

/// Spec scenario "Giving access during an outage".
#[tokio::test]
async fn without_an_answer_it_tries_again_ever_more_slowly() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    relay
        .graph
        .fail(RelationshipError::Unavailable("down".into()));
    for pause in [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300] {
        assert_eq!(relay.step().await, Step::Stopped, "before {pause}");
        relay.clock.tick(pause - 1);
        assert_eq!(relay.step().await, Step::Idle, "before {pause}");
        relay.clock.tick(1);
    }
    let report = relay.sync.report().await.unwrap();
    assert_eq!((report.waiting.changes, report.waiting.attempts), (1, 11));
    assert_eq!(report.oldest_change, Duration::seconds(1111));
    assert!(report.is_late());

    relay.graph.fail(None);
    assert_eq!(relay.step().await, Step::Delivered);
    assert_eq!(relay.stored().await, [role("ana", Role::Owner)].into());
    assert!(!relay.sync.report().await.unwrap().is_late());
}

#[tokio::test]
async fn a_new_change_does_not_wait_for_the_next_attempt() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    relay
        .graph
        .fail(RelationshipError::Unavailable("down".into()));
    assert_eq!(relay.step().await, Step::Stopped);
    relay.graph.fail(None);
    assert_eq!(relay.step().await, Step::Idle);
    relay.give("bo", Role::Viewer).await;
    assert_eq!(relay.step().await, Step::Delivered);
    assert_eq!(relay.stored().await.len(), 2);
}

/// One relationship that the model does not know must not be dropped as if the person
/// had no account.
#[tokio::test]
async fn a_refused_object_is_kept_and_tried_at_the_slowest_pace() {
    let refused = RelationshipError::RefusedOperation {
        operation: Operation::Write,
        index: 0,
        is_unknown_user: false,
        reason: "Relationship is not declared in the model".into(),
    };
    for error in [refused, RelationshipError::Rejected("no".into())] {
        let relay = Relay::new(None).await;
        relay.give("ana", Role::Owner).await;
        relay.graph.fail(error);
        assert_eq!(relay.step().await, Step::Failed);
        relay.clock.tick(299);
        assert_eq!(relay.step().await, Step::Idle);
        relay.clock.tick(1);
        relay.graph.fail(None);
        assert_eq!(relay.step().await, Step::Delivered);
        assert_eq!(relay.stored().await, [role("ana", Role::Owner)].into());
    }
}

/// Trying every object with credentials that are refused would only make noise.
#[tokio::test]
async fn a_refused_client_stops_all_deliveries_for_a_while() {
    let refusals = [
        RelationshipError::NotPermitted("no rebac:manage".into()),
        RelationshipError::NoModel,
        RelationshipError::Unsupported,
    ];
    for error in refusals {
        let relay = Relay::new(None).await;
        relay.give("ana", Role::Owner).await;
        relay.graph.fail(error);
        assert_eq!(relay.step().await, Step::Stopped);
        relay.give("bo", Role::Viewer).await;
        assert_eq!(relay.step().await, Step::Idle);
        relay.graph.fail(None);
        relay.clock.tick(300);
        assert_eq!(relay.step().await, Step::Delivered);
        assert_eq!(relay.stored().await.len(), 2);
    }
}

/// Spec scenario "A person without an account".
#[tokio::test]
async fn people_without_an_account_are_left_out_and_reported() {
    let relay = Relay::new(Some(&["ana", "bo"])).await;
    for user in ["nobody", "ana", "gone", "bo"] {
        relay.give(user, Role::Viewer).await;
    }
    assert_eq!(relay.step().await, Step::Delivered);
    let known = BTreeSet::from([role("ana", Role::Viewer), role("bo", Role::Viewer)]);
    assert_eq!(relay.stored().await, known);
    let report = relay.sync.report().await.unwrap();
    assert_eq!((report.refused, report.waiting.changes), (2, 0));
    assert_eq!(relay.sync.report().await.unwrap().refused, 0);

    // The comparison tries them again, and only them.
    relay.graph.batches();
    assert_eq!(relay.sync.compare().await.unwrap(), 1);
    assert_eq!(relay.sync.deliver_waiting().await.unwrap(), 1);
    assert_eq!(relay.graph.batches(), [(2, 0), (1, 0)]);
    assert_eq!(relay.sync.report().await.unwrap().refused, 2);
}

/// After an attempt without an answer the relay deletes what may be there. For an id that
/// no account can have the service refuses even that.
#[tokio::test]
async fn an_impossible_id_does_not_hold_up_a_removal() {
    let relay = Relay::refusing(None, Some("nobody")).await;
    for user in ["ana", "nobody", "zoe"] {
        relay.give(user, Role::Viewer).await;
    }
    let timeout = RelationshipError::Unavailable("the time is up".into());
    relay.graph.fail(timeout.clone());
    assert_eq!(relay.step().await, Step::Stopped);
    relay.graph.fail(None);
    let ws = WorkspaceId::from("ws-1");
    let remove = async |user: &str| {
        let user = user.into();
        let removed = relay.memberships.remove_workspace_member(&ws, &user);
        removed.await.unwrap();
    };
    remove("zoe").await;
    relay.clock.tick(1);
    assert_eq!(relay.step().await, Step::Delivered);

    relay.give("zoe", Role::Viewer).await;
    relay.graph.fail(timeout);
    assert_eq!(relay.step().await, Step::Stopped);
    relay.graph.fail(None);
    remove("nobody").await;
    remove("zoe").await;
    relay.clock.tick(1);
    relay.graph.batches();
    assert_eq!(relay.step().await, Step::Delivered);
    // One delete is refused, and the rest is sent again without it.
    assert_eq!(relay.graph.batches(), [(1, 2), (1, 1)]);
    assert_eq!(relay.stored().await, [role("ana", Role::Viewer)].into());
}

/// The identity service answers with one spelling of an id. Seen as two people, the
/// relay would take away what it has just given.
#[tokio::test]
async fn an_id_in_another_spelling_is_the_same_person() {
    let relay = Relay::new(None).await;
    let id = "0b6f1f6e-5d0e-4c57-9d1c-0f4f6f3a2b11";
    relay.give(&id.to_uppercase(), Role::Viewer).await;
    assert_eq!(relay.step().await, Step::Delivered);
    assert_eq!(relay.stored().await, [role(id, Role::Viewer)].into());
    assert_eq!(relay.sync.compare().await.unwrap(), 0);
}

#[tokio::test]
async fn the_comparison_finds_what_was_changed_in_the_graph() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    relay.sync.deliver_waiting().await.unwrap();
    assert_eq!(relay.sync.compare().await.unwrap(), 0);

    let foreign = RelationshipBatch {
        writes: vec![role("eve", Role::Owner)],
        deletes: vec![role("ana", Role::Owner)],
    };
    relay.graph.inner.write(&foreign).await.unwrap();
    assert_eq!(relay.sync.compare().await.unwrap(), 1);
    // It is queued already.
    assert_eq!(relay.sync.compare().await.unwrap(), 0);
    let waiting = relay.sync.report().await.unwrap().waiting;
    assert_eq!((waiting.changes, waiting.again), (0, 1));
    relay.sync.deliver_waiting().await.unwrap();
    assert_eq!(relay.stored().await, [role("ana", Role::Owner)].into());
}

#[tokio::test]
async fn only_one_process_compares() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    relay.sync.deliver_waiting().await.unwrap();
    let foreign = RelationshipBatch {
        deletes: vec![role("ana", Role::Owner)],
        ..RelationshipBatch::default()
    };
    relay.graph.inner.write(&foreign).await.unwrap();
    let turn = relay.changes.comparison_turn().await.unwrap();
    assert!(turn.is_some());
    assert_eq!(relay.sync.compare().await.unwrap(), 0);
    drop(turn);
    assert_eq!(relay.sync.compare().await.unwrap(), 1);
}

#[tokio::test]
async fn the_comparison_passes_over_single_failures_and_ends_during_an_outage() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    relay.sync.deliver_waiting().await.unwrap();
    relay
        .graph
        .fail(RelationshipError::Unavailable("down".into()));
    assert_eq!(relay.sync.compare().await.unwrap(), 0);
    for number in 0..5 {
        let document = ObjectRef::new(ObjectType::Document, format!("d-{number}"));
        let now = relay.clock.now();
        relay.changes.queue(document.clone(), now);
        let until = now + Duration::seconds(30);
        let claim = relay.changes.claim("t", now, until).await.unwrap().unwrap();
        let delivered = [Relationship::role(document, Role::Owner, &"ana".into())].into();
        relay.changes.finish(&claim, &delivered, now).await.unwrap();
    }
    assert!(relay.sync.compare().await.is_err());
}

/// The backfill, behind changes of access.
#[tokio::test]
async fn everything_can_be_queued_again() {
    let relay = Relay::new(None).await;
    let membership = WorkspaceMembership {
        workspace_id: WorkspaceId::from("ws-1"),
        user_id: "ana".into(),
        role: Role::Owner,
        granted_at: relay.clock.now(),
    };
    // From before the triggers: stored, but not queued.
    let stored = relay.memberships.add_workspace_member(&membership).await;
    stored.unwrap();
    for (queued, in_queue) in [(1, 1), (0, 1)] {
        assert_eq!(queue_everything(&*relay.changes).await.unwrap(), queued);
        let waiting = relay.changes.waiting().await.unwrap();
        assert_eq!((waiting.changes, waiting.again), (0, in_queue));
    }
    let deleted = ObjectRef::new(ObjectType::Document, "deleted");
    relay.changes.queue(deleted.clone(), relay.clock.now());
    let (now, until) = (relay.clock.now(), relay.clock.now() + Duration::seconds(30));
    let first = relay.changes.claim("t", now, until).await.unwrap();
    assert_eq!(first.unwrap().object, deleted);
    assert_eq!(relay.sync.deliver_waiting().await.unwrap(), 1);
    assert_eq!(relay.stored().await, [role("ana", Role::Owner)].into());
}

/// What a request does after a change, and how many milliseconds it waits for it.
async fn deliver_in_request(relay: &Relay) -> u128 {
    let started = tokio::time::Instant::now();
    let delivery = AccessDelivery {
        sync: relay.sync.clone(),
        news: relay.news.clone(),
    };
    delivery.deliver(workspace(), vec!["ws-1".into()]).await;
    started.elapsed().as_millis()
}

async fn is_queued(relay: &Relay) -> bool {
    let queued = relay.changes.queued(&[workspace()]).await.unwrap();
    !queued.is_empty()
}

#[tokio::test(start_paused = true)]
async fn a_request_delivers_its_own_change_and_no_other() {
    let relay = Relay::new(None).await;
    let other = ObjectRef::new(ObjectType::Folder, "other");
    relay.changes.queue(other.clone(), relay.clock.now());
    relay.give("ana", Role::Owner).await;
    assert_eq!(deliver_in_request(&relay).await, 0);
    assert_eq!(relay.stored().await, [role("ana", Role::Owner)].into());
    let queued = relay.changes.queued(&[workspace(), other.clone()]).await;
    assert_eq!(queued.unwrap(), [other]);
    // Nothing is queued any more.
    assert_eq!(deliver_in_request(&relay).await, 0);
}

#[tokio::test(start_paused = true)]
async fn a_request_does_not_wait_for_an_answer_that_does_not_come() {
    for error in [
        RelationshipError::Unavailable("down".into()),
        RelationshipError::NotPermitted("no".into()),
        RelationshipError::Rejected("no".into()),
    ] {
        let relay = Relay::new(None).await;
        relay.give("ana", Role::Owner).await;
        relay.graph.fail(error);
        assert_eq!(deliver_in_request(&relay).await, 0);
        assert!(is_queued(&relay).await);
        assert_eq!(relay.changes.waiting().await.unwrap().attempts, 1);
    }
}

/// Access that is removed must end without the delivery, and access that is given is there
/// only after it.
#[tokio::test(start_paused = true)]
async fn the_news_waits_a_moment_for_the_delivery_and_comes_again_after_it() {
    let told = async |delay: u64, error: Option<RelationshipError>| {
        let relay = Relay::new(None).await;
        relay.give("ana", Role::Owner).await;
        relay.graph.fail(error);
        *relay.graph.delay.lock().unwrap() = std::time::Duration::from_millis(delay);
        let (mut listener, started) = (relay.news.listen(), tokio::time::Instant::now());
        let listening = tokio::spawn(async move {
            let mut told = Vec::new();
            let limit = started + std::time::Duration::from_secs(10);
            let workspace = "ws-1".into();
            while let Ok(()) = tokio::time::timeout_at(limit, listener.changed(&workspace)).await {
                told.push(started.elapsed().as_millis());
            }
            told
        });
        deliver_in_request(&relay).await;
        listening.await.unwrap()
    };
    let down = || Some(RelationshipError::Unavailable("down".into()));
    assert_eq!(told(100, None).await, [100]);
    assert_eq!(told(0, down()).await, [0]);
    assert_eq!(told(1_000, None).await, [250, 1_000]);
    // Also after the request has stopped waiting.
    assert_eq!(told(3_000, None).await, [250, 3_000]);
}

/// The delivery goes on, so nothing waits for the end of its lease.
#[tokio::test(start_paused = true)]
async fn a_request_waits_2_seconds_at_most() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    *relay.graph.delay.lock().unwrap() = std::time::Duration::from_secs(3);
    assert_eq!(deliver_in_request(&relay).await, 2_000);
    assert!(is_queued(&relay).await);
    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    assert!(!is_queued(&relay).await);
    assert_eq!(relay.stored().await, [role("ana", Role::Owner)].into());
}

#[tokio::test(start_paused = true)]
async fn a_request_waits_for_a_relay_that_delivers_its_change() {
    let relay = Relay::new(None).await;
    relay.give("ana", Role::Owner).await;
    *relay.graph.delay.lock().unwrap() = std::time::Duration::from_millis(500);
    let other = relay.sync.clone();
    let other = tokio::spawn(async move { other.deliver_next().await.unwrap() });
    tokio::task::yield_now().await;
    let waited = deliver_in_request(&relay).await;
    assert!((500..600).contains(&waited), "{waited}");
    assert_eq!(other.await.unwrap(), Step::Delivered);
    assert_eq!(relay.graph.batches().len(), 1);

    // One that does not come back.
    relay.give("bo", Role::Viewer).await;
    let (now, minute) = (relay.clock.now(), Duration::minutes(1));
    let lost = relay.changes.claim("lost", now, now + minute).await;
    assert!(lost.unwrap().is_some());
    assert_eq!(deliver_in_request(&relay).await, 2_000);
}
