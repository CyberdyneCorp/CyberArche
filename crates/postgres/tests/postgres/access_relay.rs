//! The relay on PostgreSQL, stopped at every step, twice at once and during changes
//! (relationship-permissions spec). In the end the graph always matches the rows.

use crate::support::*;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::memory::{FixedClock, MemoryRelationships};
use cyberarche_application::ports::access_changes::{AccessChanges, Claim, Known, Turn, Waiting};
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipError, RelationshipResult, Relationships,
};
use cyberarche_application::ports::telemetry::IdGenerator;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_application::use_cases::access_sync::{
    AccessSync, Step, SyncState, queue_everything,
};
use cyberarche_domain::ids::{UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use cyberarche_postgres::*;
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use uuid::Uuid;

/// Stops the relay at the `at`-th step, as if its process ended there. Zero is never.
#[derive(Default)]
struct Crash {
    at: usize,
    steps: AtomicUsize,
    reached: Notify,
}

impl Crash {
    fn at(at: usize) -> Arc<Self> {
        let crash = Self {
            at,
            ..Self::default()
        };
        Arc::new(crash)
    }

    async fn step(&self) {
        if self.steps.fetch_add(1, Ordering::SeqCst) + 1 == self.at {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
    }

    /// Runs a call that may have effects, with a step on both sides.
    async fn around<T>(&self, call: impl Future<Output = T>) -> T {
        self.step().await;
        let result = call.await;
        self.step().await;
        result
    }
}

struct Changes {
    inner: PostgresAccessChanges,
    crash: Arc<Crash>,
}

#[async_trait]
impl AccessChanges for Changes {
    async fn claim(
        &self,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>> {
        self.crash.around(self.inner.claim(token, now, until)).await
    }

    async fn claim_object(
        &self,
        object: &ObjectRef,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>> {
        let claim = self.inner.claim_object(object, token, now, until);
        self.crash.around(claim).await
    }

    async fn delivered(&self, object: &ObjectRef) -> AppResult<Option<Known>> {
        self.inner.delivered(object).await
    }

    async fn remember(
        &self,
        claim: &Claim,
        possible: &BTreeSet<Relationship>,
        until: DateTime<Utc>,
    ) -> AppResult<bool> {
        let remember = self.inner.remember(claim, possible, until);
        self.crash.around(remember).await
    }

    async fn finish(
        &self,
        claim: &Claim,
        delivered: &BTreeSet<Relationship>,
        now: DateTime<Utc>,
    ) -> AppResult<bool> {
        let finish = self.inner.finish(claim, delivered, now);
        self.crash.around(finish).await
    }

    async fn postpone(&self, claim: &Claim, at: DateTime<Utc>, error: &str) -> AppResult<()> {
        self.inner.postpone(claim, at, error).await
    }

    async fn queue_again(&self, objects: &[ObjectRef]) -> AppResult<usize> {
        self.inner.queue_again(objects).await
    }

    async fn objects(
        &self,
        kind: ObjectType,
        after: Option<&str>,
        limit: usize,
    ) -> AppResult<Vec<String>> {
        self.inner.objects(kind, after, limit).await
    }

    async fn queued(&self, objects: &[ObjectRef]) -> AppResult<Vec<ObjectRef>> {
        self.inner.queued(objects).await
    }

    async fn workspaces_inside(&self, object: &ObjectRef) -> AppResult<Vec<WorkspaceId>> {
        self.inner.workspaces_inside(object).await
    }

    async fn changing(&self, objects: &[ObjectRef]) -> AppResult<HashSet<ObjectRef>> {
        self.inner.changing(objects).await
    }

    async fn waiting(&self) -> AppResult<Waiting> {
        self.inner.waiting().await
    }

    async fn comparison_turn(&self) -> AppResult<Option<Turn>> {
        self.inner.comparison_turn().await
    }
}

/// The graph that all relays of a test share.
#[derive(Default)]
struct Graph {
    inner: MemoryRelationships,
    /// The objects that are being written, each by one relay only.
    writing: Mutex<HashSet<ObjectRef>>,
    delay: Duration,
    batches: AtomicUsize,
    /// The batch that gets no answer, though it takes effect.
    lost_answer: Option<usize>,
    /// Runs on the database during the first batch.
    during: Mutex<Option<(Arc<TestDatabase>, String)>>,
}

impl Graph {
    fn begin(&self, batch: &RelationshipBatch) -> ObjectRef {
        let mut of_batch = batch.writes.iter().chain(&batch.deletes);
        let object = of_batch.next().unwrap().object.clone();
        assert!(of_batch.all(|relationship| relationship.object == object));
        let is_free = self.writing.lock().unwrap().insert(object.clone());
        assert!(is_free, "two relays write {object:?}");
        object
    }
}

#[async_trait]
impl Relationships for Graph {
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        let object = self.begin(batch);
        let during = self.during.lock().unwrap().take();
        if let Some((db, sql)) = during {
            db.sql(&sql).await;
        }
        tokio::time::sleep(self.delay).await;
        let written = self.inner.write(batch).await;
        self.writing.lock().unwrap().remove(&object);
        let number = self.batches.fetch_add(1, Ordering::SeqCst) + 1;
        if self.lost_answer == Some(number) {
            return Err(RelationshipError::Unavailable("the time is up".into()));
        }
        written
    }

    async fn check_bulk(&self, _: &UserId, _: &[Check]) -> RelationshipResult<Vec<Decision>> {
        unreachable!("the relay asks for no decisions")
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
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

/// The relay's calls to the graph, which can be interrupted too.
struct Interrupted {
    graph: Arc<Graph>,
    crash: Arc<Crash>,
}

#[async_trait]
impl Relationships for Interrupted {
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        self.crash.around(self.graph.write(batch)).await
    }

    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>> {
        self.graph.check_bulk(user, checks).await
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        self.graph.of_object(object).await
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        self.graph.read_model().await
    }

    async fn write_model(&self, model: &RelationshipModel) -> RelationshipResult<()> {
        self.graph.write_model(model).await
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        self.graph.missing_scopes().await
    }
}

struct RandomIds;

impl IdGenerator for RandomIds {
    fn new_id(&self) -> String {
        Uuid::new_v4().to_string()
    }
}

struct World {
    db: Arc<TestDatabase>,
    graph: Arc<Graph>,
    clock: Arc<FixedClock>,
}

impl World {
    /// The workspace "ws-1" with the teamspace "ts-1" and in it the folder "f-1".
    async fn new(graph: Graph) -> Option<Self> {
        let db = Arc::new(TestDatabase::create().await?);
        db.sql(
            "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
             VALUES ('ws-1', 'acme', 'WS', 'alice', now());
             INSERT INTO workspace_memberships (workspace_id, user_id, role, granted_at)
             VALUES ('ws-1', 'alice', 'owner', now());
             INSERT INTO teamspaces (id, workspace_id, tenant_id, name, icon, created_by,
                 created_at)
             VALUES ('ts-1', 'ws-1', 'acme', 'One', 'T', 'alice', now());
             INSERT INTO teamspace_memberships (teamspace_id, user_id, role, granted_at)
             VALUES ('ts-1', 'alice', 'owner', now());
             INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, created_at,
                 teamspace_id, owner_id)
             VALUES ('f-1', 'ws-1', 'acme', 'F', 'alice', now(), 'ts-1', 'alice');
             INSERT INTO folder_grants (folder_id, user_id, role, granted_by, granted_at)
             VALUES ('f-1', 'bob', 'viewer', 'alice', now());",
        )
        .await;
        graph.write_model(access_model()).await.unwrap();
        Some(Self {
            db,
            graph: Arc::new(graph),
            clock: Arc::default(),
        })
    }

    async fn add_document(&self, id: &str) {
        self.db
            .sql(&format!(
                "INSERT INTO documents (id, workspace_id, tenant_id, title, created_by,
                     created_at, updated_at, teamspace_id, folder_id, owner_id)
                 VALUES ('{id}', 'ws-1', 'acme', 'D', 'alice', now(), now(), 'ts-1', 'f-1',
                     'alice');
                 INSERT INTO document_grants (document_id, user_id, role, granted_at)
                 VALUES ('{id}', 'bob', 'viewer', now()), ('{id}', 'carol', 'owner', now());"
            ))
            .await;
    }

    fn rows(&self) -> AccessRows {
        let db = || Database::clone(&self.db);
        AccessRows {
            memberships: Arc::new(PostgresMemberships(db())),
            teamspaces: Arc::new(PostgresTeamspaces(db())),
            folders: Arc::new(PostgresFolders(db())),
            documents: Arc::new(PostgresDocuments(db())),
        }
    }

    fn relay_with(&self, crash: &Arc<Crash>) -> AccessSync {
        AccessSync {
            changes: Arc::new(Changes {
                inner: PostgresAccessChanges(Database::clone(&self.db)),
                crash: crash.clone(),
            }),
            rows: self.rows(),
            relationships: Arc::new(Interrupted {
                graph: self.graph.clone(),
                crash: crash.clone(),
            }),
            clock: self.clock.clone(),
            ids: Arc::new(RandomIds),
            state: SyncState::default(),
        }
    }

    fn relay(&self) -> AccessSync {
        self.relay_with(&Crash::at(0))
    }

    /// Delivers everything, also what an ended relay has left behind.
    async fn catch_up(&self) {
        self.clock.tick(31);
        self.relay().deliver_waiting().await.unwrap();
        let count = "SELECT count(*)::text FROM access_changes";
        assert_eq!(self.db.text(count).await, "0");
    }

    async fn in_graph(&self, object: &ObjectRef) -> BTreeSet<Relationship> {
        self.graph.of_object(object).await.unwrap()
    }

    /// Compares every object, and those of `deleted`, which must have nothing.
    async fn assert_in_step(&self, deleted: &[&ObjectRef], context: &str) {
        let changes = PostgresAccessChanges(Database::clone(&self.db));
        for kind in ObjectType::ALL {
            for id in changes.objects(kind, None, 1_000).await.unwrap() {
                let object = ObjectRef::new(kind, id);
                let wanted = self.rows().relationships(&object).await.unwrap();
                assert!(!wanted.is_empty(), "{context}: {object:?}");
                assert_eq!(self.in_graph(&object).await, wanted, "{context}");
                let known = changes.delivered(&object).await.unwrap().unwrap();
                assert!(known.is_confirmed, "{context}: {object:?}");
                assert_eq!(known.relationships, wanted, "{context}");
            }
        }
        for object in deleted {
            assert!(self.in_graph(object).await.is_empty(), "{context}");
        }
    }
}

/// Delivers one object and tells whether the relay got to the end.
async fn step(relay: &AccessSync, crash: &Crash) -> bool {
    tokio::select! {
        step = relay.deliver_next() => {
            assert_eq!(step.unwrap(), Step::Delivered);
            true
        }
        () = crash.reached.notified() => false,
    }
}

/// Spec scenario "A crash during delivery": wherever the relay stops, and whatever happens
/// to the object before another one goes on.
#[tokio::test]
async fn a_relay_that_stops_at_any_step_leaves_nothing_behind() {
    let afterwards = [
        "SELECT 1",
        "DELETE FROM document_grants WHERE document_id = 'ID'",
        "DELETE FROM documents WHERE id = 'ID'",
    ];
    for after in afterwards {
        let Some(world) = World::new(Graph::default()).await else {
            return;
        };
        world.catch_up().await;
        let mut stopped = 0;
        loop {
            let id = format!("d-{stopped}");
            world.add_document(&id).await;
            world.catch_up().await;
            let change = format!(
                "BEGIN;
                 UPDATE document_grants SET role = 'editor'
                 WHERE document_id = '{id}' AND user_id = 'bob';
                 DELETE FROM document_grants WHERE document_id = '{id}' AND user_id = 'carol';
                 INSERT INTO document_grants (document_id, user_id, role, granted_at)
                 VALUES ('{id}', 'dave', 'annotator', now());
                 UPDATE documents SET folder_id = NULL WHERE id = '{id}';
                 COMMIT;"
            );
            world.db.sql(&change).await;
            let crash = Crash::at(stopped + 1);
            let is_done = step(&world.relay_with(&crash), &crash).await;
            world.db.sql(&after.replace("ID", &id)).await;
            world.catch_up().await;
            let object = ObjectRef::new(ObjectType::Document, id.as_str());
            let is_deleted = after.contains("FROM documents");
            let deleted: &[_] = if is_deleted { &[&object] } else { &[] };
            let context = format!("{after} after step {stopped}");
            world.assert_in_step(deleted, &context).await;
            if is_done {
                break;
            }
            stopped += 1;
        }
        // Before and after each of: claim, remember, write, finish.
        assert_eq!(stopped, 8);
    }
}

/// The answer to a write is lost, and the person loses access before the next attempt.
#[tokio::test]
async fn a_write_without_an_answer_is_not_forgotten() {
    // After one batch each for the workspace, the teamspace, the folder and the document.
    let graph = Graph {
        lost_answer: Some(5),
        ..Graph::default()
    };
    let Some(world) = World::new(graph).await else {
        return;
    };
    world.add_document("d").await;
    world.catch_up().await;
    let change = "UPDATE document_grants SET role = 'editor' WHERE user_id = 'bob'";
    world.db.sql(change).await;
    let relay = world.relay();
    assert_eq!(relay.deliver_next().await.unwrap(), Step::Stopped);
    world
        .db
        .sql("DELETE FROM document_grants WHERE user_id = 'bob'")
        .await;
    world.catch_up().await;
    world.assert_in_step(&[], "after the lost answer").await;
}

#[tokio::test]
async fn a_change_during_a_delivery_is_delivered_too() {
    let Some(world) = World::new(Graph::default()).await else {
        return;
    };
    world.add_document("d").await;
    let removal = "DELETE FROM document_grants WHERE user_id = 'bob'".to_owned();
    // The document is not delivered first, so its queue entry is the only one left.
    world
        .db
        .sql("DELETE FROM access_changes WHERE object_type <> 'document'")
        .await;
    *world.graph.during.lock().unwrap() = Some((world.db.clone(), removal));
    let relay = world.relay();
    assert_eq!(relay.deliver_next().await.unwrap(), Step::Delivered);
    let document = ObjectRef::new(ObjectType::Document, "d");
    let bob_is_there = async || {
        let known = world.in_graph(&document).await;
        known.iter().any(|known| known.subject().1 == "bob")
    };
    assert!(bob_is_there().await);
    assert_eq!(relay.deliver_next().await.unwrap(), Step::Delivered);
    assert!(!bob_is_there().await);
    assert_eq!(relay.deliver_next().await.unwrap(), Step::Idle);
}

/// Members of "ws-1" with the numbers from `first` to `last`.
fn many_members(first: usize, last: usize) -> String {
    format!(
        "INSERT INTO workspace_memberships (workspace_id, user_id, role, granted_at)
         SELECT 'ws-1', 'user-' || n, 'viewer', now()
         FROM generate_series({first}, {last}) AS n;"
    )
}

#[tokio::test]
async fn an_object_with_more_than_100_people_takes_several_batches() {
    let graph = Graph {
        lost_answer: Some(2),
        ..Graph::default()
    };
    let Some(world) = World::new(graph).await else {
        return;
    };
    let only_workspace = "DELETE FROM access_changes WHERE object_type <> 'workspace'";
    let give = [&many_members(1, 250), only_workspace].concat();
    world.db.sql(&give).await;
    // It stops after 200 people, and half of all are others when it goes on.
    let relay = world.relay();
    assert_eq!(relay.deliver_next().await.unwrap(), Step::Stopped);
    let workspace = ObjectRef::new(ObjectType::Workspace, "ws-1");
    assert_eq!(world.in_graph(&workspace).await.len(), 200);
    let replace = [
        "DELETE FROM workspace_memberships WHERE user_id LIKE 'user-1%';",
        &many_members(300, 450),
    ]
    .concat();
    world.db.sql(&replace).await;
    world.catch_up().await;
    let wanted = world.rows().relationships(&workspace).await.unwrap();
    assert!(wanted.len() > 200);
    assert_eq!(world.in_graph(&workspace).await, wanted);

    world.db.sql("DELETE FROM workspace_memberships").await;
    world.catch_up().await;
    assert!(world.in_graph(&workspace).await.is_empty());
}

/// `Graph` fails the test when both write the same object at the same time.
#[tokio::test]
async fn two_relays_at_once_share_the_work() {
    let graph = Graph {
        delay: Duration::from_millis(3),
        ..Graph::default()
    };
    let Some(world) = World::new(graph).await else {
        return;
    };
    for number in 0..12 {
        world.add_document(&format!("d-{number}")).await;
    }
    let changes = async {
        for round in 0..15 {
            let role = ["viewer", "editor", "annotator"][round % 3];
            let document = round % 4;
            let change = format!(
                "UPDATE document_grants SET role = '{role}' WHERE document_id < 'd-5';
                 UPDATE documents SET folder_id = CASE WHEN folder_id IS NULL THEN 'f-1' END
                 WHERE id = 'd-{document}';"
            );
            world.db.sql(&change).await;
        }
        world.db.sql("DELETE FROM documents WHERE id = 'd-3'").await;
    };
    let work = async || {
        let relay = world.relay();
        let mut delivered = 0;
        for _ in 0..40 {
            delivered += relay.deliver_waiting().await.unwrap();
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        delivered
    };
    let ((), first, second) = tokio::join!(changes, work(), work());
    assert!(first > 0 && second > 0, "{first} and {second}");
    world.catch_up().await;
    let deleted = ObjectRef::new(ObjectType::Document, "d-3");
    world.assert_in_step(&[&deleted], "after both").await;
}

/// Spec scenario "A deleted teamspace".
#[tokio::test]
async fn a_deleted_teamspace_takes_its_relationships_along() {
    let Some(world) = World::new(Graph::default()).await else {
        return;
    };
    world.add_document("d").await;
    world.catch_up().await;
    world.assert_in_step(&[], "before").await;
    world.db.sql("DELETE FROM teamspaces").await;
    world.catch_up().await;
    let gone = [
        ObjectRef::new(ObjectType::Teamspace, "ts-1"),
        ObjectRef::new(ObjectType::Folder, "f-1"),
    ];
    let gone = [&gone[0], &gone[1]];
    world.assert_in_step(&gone, "after").await;

    // Its document is private now.
    let document = ObjectRef::new(ObjectType::Document, "d");
    let owner = world.in_graph(&document).await;
    let owner = owner
        .iter()
        .map(|known| (known.relation(), known.subject().1));
    let expected = BTreeSet::from([("owner", "alice"), ("owner", "carol"), ("viewer", "bob")]);
    assert_eq!(owner.collect::<BTreeSet<_>>(), expected);
}

/// Spec for `access sync`: what was stored before the migration, also when the graph has
/// something else.
#[tokio::test]
async fn the_backfill_delivers_what_was_stored_before_the_triggers() {
    let Some(world) = World::new(Graph::default()).await else {
        return;
    };
    world.add_document("d").await;
    world.db.sql("DELETE FROM access_changes").await;
    let document = ObjectRef::new(ObjectType::Document, "d");
    let foreign = RelationshipBatch {
        writes: vec![Relationship::role(document, Role::Owner, &"eve".into())],
        ..RelationshipBatch::default()
    };
    world.graph.write(&foreign).await.unwrap();
    let changes = PostgresAccessChanges(Database::clone(&world.db));
    for queued in [4, 0] {
        assert_eq!(queue_everything(&changes).await.unwrap(), queued);
    }
    world.catch_up().await;
    world.assert_in_step(&[], "after the backfill").await;
}
