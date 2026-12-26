//! What the triggers of migration 0027 queue, table by table, and the queue itself
//! (relationship-permissions spec).

use crate::support::*;
use chrono::TimeDelta;
use cyberarche_application::memory::{
    MemoryAccessChanges, MemoryDocuments, MemoryFolders, MemoryTeamspaces, MemoryWorkspaces,
};
use cyberarche_application::ports::access_changes::{AccessChanges, Claim, Known};
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::repositories::{DocumentRepository, MembershipRepository};
use cyberarche_application::ports::teamspaces::TeamspaceRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use cyberarche_postgres::*;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// What is queued, as "type id", in order. Empties the queue.
async fn queued(db: &TestDatabase) -> Vec<String> {
    let rows = db
        .report("DELETE FROM access_changes RETURNING object_type || ' ' || object_id")
        .await;
    let mut queued: Vec<String> = rows.into_iter().flatten().collect();
    queued.sort_unstable();
    queued
}

/// In "ws-1" the teamspaces "ts-1" and "ts-2". In "ts-1" the folder "top" with the folder
/// "sub", and a document in each: "d-top" and "d-sub". The folder "own" and the documents
/// "d-own" in it and "loose" are private to alice.
async fn places() -> Option<TestDatabase> {
    let db = TestDatabase::create().await?;
    db.sql(
        "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
         VALUES ('ws-1', 'acme', 'WS', 'alice', now());
         INSERT INTO teamspaces (id, workspace_id, tenant_id, name, icon, created_by, created_at)
         VALUES ('ts-1', 'ws-1', 'acme', 'One', 'T', 'alice', now()),
                ('ts-2', 'ws-1', 'acme', 'Two', 'T', 'alice', now());
         INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, created_at,
             teamspace_id, parent_folder_id, owner_id)
         VALUES ('top', 'ws-1', 'acme', 'T', 'alice', now(), 'ts-1', NULL, 'alice'),
                ('sub', 'ws-1', 'acme', 'S', 'alice', now(), 'ts-1', 'top', 'alice'),
                ('own', 'ws-1', 'acme', 'O', 'alice', now(), NULL, NULL, 'alice');
         INSERT INTO documents (id, workspace_id, tenant_id, title, created_by, created_at,
             updated_at, teamspace_id, folder_id, owner_id)
         VALUES ('d-top', 'ws-1', 'acme', 'D', 'alice', now(), now(), 'ts-1', 'top', 'alice'),
                ('d-sub', 'ws-1', 'acme', 'D', 'alice', now(), now(), 'ts-1', 'sub', 'alice'),
                ('d-own', 'ws-1', 'acme', 'D', 'alice', now(), now(), NULL, 'own', 'alice'),
                ('loose', 'ws-1', 'acme', 'D', 'alice', now(), now(), NULL, NULL, 'alice');",
    )
    .await;
    let new = [
        "document d-own",
        "document d-sub",
        "document d-top",
        "document loose",
        "folder own",
        "folder sub",
        "folder top",
        "teamspace ts-1",
        "teamspace ts-2",
    ];
    assert_eq!(queued(&db).await, new);
    Some(db)
}

#[tokio::test]
async fn workspace_memberships_queue_their_workspace() {
    let Some(db) = places().await else { return };
    let memberships = PostgresMemberships(db.clone());
    for role in [Role::Viewer, Role::Editor] {
        let membership = WorkspaceMembership {
            workspace_id: ws_1(),
            user_id: bob(),
            role,
            granted_at: now(),
        };
        let given = memberships.add_workspace_member(&membership).await;
        given.unwrap();
        assert_eq!(queued(&db).await, ["workspace ws-1"]);
    }
    let removed = memberships.remove_workspace_member(&ws_1(), &bob()).await;
    removed.unwrap();
    assert_eq!(queued(&db).await, ["workspace ws-1"]);
}

#[tokio::test]
async fn teamspace_memberships_queue_their_teamspace() {
    let Some(db) = places().await else { return };
    let teamspaces = PostgresTeamspaces(db.clone());
    for role in [Role::Viewer, Role::Editor] {
        let membership = TeamspaceMembership {
            teamspace_id: "ts-1".into(),
            user_id: bob(),
            role,
            granted_at: now(),
        };
        teamspaces.add_member(&membership).await.unwrap();
        assert_eq!(queued(&db).await, ["teamspace ts-1"]);
    }
    let removed = teamspaces.remove_member(&"ts-1".into(), &bob()).await;
    removed.unwrap();
    assert_eq!(queued(&db).await, ["teamspace ts-1"]);
}

#[tokio::test]
async fn folder_grants_queue_their_folder() {
    let Some(db) = places().await else { return };
    let folders = PostgresFolders(db.clone());
    for role in [Role::Viewer, Role::Editor] {
        let grant = FolderGrant {
            folder_id: "sub".into(),
            user_id: bob(),
            role,
            granted_by: alice(),
            granted_at: now(),
        };
        folders.add_grant(&grant).await.unwrap();
        assert_eq!(queued(&db).await, ["folder sub"]);
    }
    folders.remove_grant(&"sub".into(), &bob()).await.unwrap();
    assert_eq!(queued(&db).await, ["folder sub"]);
}

#[tokio::test]
async fn document_grants_queue_their_document() {
    let Some(db) = places().await else { return };
    let memberships = PostgresMemberships(db.clone());
    for role in [Role::Viewer, Role::Editor] {
        let grant = DocumentGrant {
            document_id: "loose".into(),
            user_id: bob(),
            role,
            granted_at: now(),
        };
        memberships.add_document_grant(&grant).await.unwrap();
        assert_eq!(queued(&db).await, ["document loose"]);
    }
    let removed = memberships
        .remove_document_grant(&"loose".into(), &bob())
        .await;
    removed.unwrap();
    assert_eq!(queued(&db).await, ["document loose"]);
}

/// Runs each statement and compares what it queued.
async fn assert_queues(db: &TestDatabase, cases: &[(&str, &[&str])]) {
    for (sql, expected) in cases {
        db.sql(sql).await;
        assert_eq!(queued(db).await, *expected, "{sql}");
    }
}

#[tokio::test]
async fn teamspaces_are_queued_but_not_when_they_are_renamed() {
    let Some(db) = places().await else { return };
    db.sql(
        "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
         VALUES ('ws-2', 'acme', 'Other', 'alice', now())",
    )
    .await;
    let cases: [(&str, &[&str]); 4] = [
        ("UPDATE teamspaces SET name = 'New', icon = 'N'", &[]),
        (
            "UPDATE teamspaces SET workspace_id = 'ws-2' WHERE id = 'ts-2'",
            &["teamspace ts-2"],
        ),
        (
            "DELETE FROM teamspaces WHERE id = 'ts-2'",
            &["teamspace ts-2"],
        ),
        // Without members or anything else to remove.
        ("DELETE FROM workspaces WHERE id = 'ws-2'", &[]),
    ];
    assert_queues(&db, &cases).await;
}

#[tokio::test]
async fn folders_are_queued_when_their_place_or_owner_changes() {
    let Some(db) = places().await else { return };
    let cases: [(&str, &[&str]); 7] = [
        ("UPDATE folders SET name = 'New'", &[]),
        (
            "UPDATE folders SET parent_folder_id = parent_folder_id",
            &[],
        ),
        (
            "UPDATE folders SET parent_folder_id = NULL WHERE id = 'sub'",
            &["folder sub"],
        ),
        (
            "UPDATE folders SET owner_id = 'bob' WHERE id = 'own'",
            &["folder own"],
        ),
        // Versions from before owners were stored leave it out.
        (
            "UPDATE folders SET owner_id = NULL, created_by = 'bob' WHERE id = 'own'",
            &[],
        ),
        // Nothing is looked up for what is inside, which would read all documents once
        // for each folder of a move.
        (
            "UPDATE folders SET teamspace_id = 'ts-2' WHERE id = 'sub'",
            &["folder sub"],
        ),
        (
            "DELETE FROM folders WHERE id = 'own'",
            &["document d-own", "folder own"],
        ),
    ];
    assert_queues(&db, &cases).await;
}

/// Spec scenario "saving a title queues nothing".
#[tokio::test]
async fn documents_are_queued_when_their_place_or_owner_changes() {
    let Some(db) = places().await else { return };
    let documents = PostgresDocuments(db.clone());
    let mut document = documents
        .get(&acme(), &"loose".into())
        .await
        .unwrap()
        .unwrap();
    document.title = "New".into();
    documents.update(&document).await.unwrap();
    let positions = [("loose".into(), 7)];
    documents.set_positions(&positions, now()).await.unwrap();
    let trashed = documents.set_trashed(&document, true, now()).await.unwrap();
    documents.set_trashed(&trashed, false, now()).await.unwrap();
    assert!(queued(&db).await.is_empty());

    let cases: [(&str, &[&str]); 6] = [
        (
            "UPDATE documents SET parent_id = 'd-top' WHERE id = 'loose'",
            &[],
        ),
        (
            "UPDATE documents SET folder_id = 'own' WHERE id = 'loose'",
            &["document loose"],
        ),
        (
            "UPDATE documents SET teamspace_id = 'ts-1' WHERE id = 'loose'",
            &["document loose"],
        ),
        (
            "UPDATE documents SET owner_id = 'bob' WHERE id = 'loose'",
            &["document loose"],
        ),
        // Deleting a document takes those below it along.
        (
            "DELETE FROM documents WHERE id = 'd-top'",
            &["document d-top", "document loose"],
        ),
        // As a version from before the migration inserts.
        (
            "INSERT INTO documents (id, workspace_id, tenant_id, title, created_by, created_at,
                 updated_at)
             VALUES ('old', 'ws-1', 'acme', 'D', 'alice', now(), now())",
            &["document old"],
        ),
    ];
    assert_queues(&db, &cases).await;
}

const GRANTS: &str = "
    INSERT INTO workspace_memberships (workspace_id, user_id, role, granted_at)
    VALUES ('ws-1', 'alice', 'owner', now());
    INSERT INTO teamspace_memberships (teamspace_id, user_id, role, granted_at)
    VALUES ('ts-1', 'alice', 'owner', now()), ('ts-1', 'bob', 'editor', now());
    INSERT INTO folder_grants (folder_id, user_id, role, granted_by, granted_at)
    VALUES ('top', 'carol', 'viewer', 'alice', now()),
           ('sub', 'carol', 'editor', 'alice', now());
    INSERT INTO document_grants (document_id, user_id, role, granted_at)
    VALUES ('d-sub', 'bob', 'viewer', now());";

/// Cascading deletes remove grants that no application code sees.
#[tokio::test]
async fn cascading_deletes_queue_everything_they_reach() {
    let in_folder = [
        "document d-sub",
        "document d-top",
        "folder sub",
        "folder top",
    ];
    let in_teamspace = [&in_folder[..], &["teamspace ts-1"]].concat();
    let in_workspace = [
        "document d-own",
        "document d-sub",
        "document d-top",
        "document loose",
        "folder own",
        "folder sub",
        "folder top",
        "teamspace ts-1",
        "teamspace ts-2",
        "workspace ws-1",
    ];
    let cases: [(&str, &[&str]); 3] = [
        ("DELETE FROM folders WHERE id = 'top'", &in_folder),
        ("DELETE FROM teamspaces WHERE id = 'ts-1'", &in_teamspace),
        ("DELETE FROM workspaces WHERE id = 'ws-1'", &in_workspace),
    ];
    for (delete, expected) in cases {
        let Some(db) = places().await else { return };
        db.sql(GRANTS).await;
        queued(&db).await;
        assert_queues(&db, &[(delete, expected)]).await;
    }
}

#[tokio::test]
async fn a_change_that_is_rolled_back_queues_nothing() {
    let Some(db) = places().await else { return };
    db.sql("BEGIN; UPDATE documents SET teamspace_id = 'ts-2'; ROLLBACK;")
        .await;
    assert!(queued(&db).await.is_empty());
}

/// Both queues, each with one change of access to each of `ids`.
struct Queue {
    changes: Arc<dyn AccessChanges>,
    memory: Option<Arc<MemoryAccessChanges>>,
    database: Option<TestDatabase>,
}

fn object(id: &str) -> ObjectRef {
    ObjectRef::new(ObjectType::Document, id)
}

impl Queue {
    async fn all() -> Vec<Self> {
        let memory = Arc::new(MemoryAccessChanges::default());
        let mut all = vec![Self {
            changes: memory.clone(),
            memory: Some(memory),
            database: None,
        }];
        all.extend(TestDatabase::create().await.map(|db| Self {
            changes: Arc::new(PostgresAccessChanges(db.clone())),
            memory: None,
            database: Some(db),
        }));
        all
    }

    /// Queues a change as storage does.
    async fn change(&self, id: &str) {
        if let Some(memory) = &self.memory {
            memory.queue(object(id), now());
        }
        if let Some(db) = &self.database {
            db.sql(&format!(
                "SELECT queue_access_changes('document', ARRAY['{id}'])"
            ))
            .await;
        }
    }

    async fn claim(&self, token: &str, minute: i64) -> Option<Claim> {
        let (now, until) = (minutes_later(minute), minutes_later(minute + 1));
        self.changes.claim(token, now, until).await.unwrap()
    }

    async fn finish(&self, claim: &Claim, delivered: &BTreeSet<Relationship>) -> bool {
        let finished = self.changes.finish(claim, delivered, now()).await;
        finished.unwrap()
    }

    async fn delivered(&self, id: &str) -> Option<Known> {
        self.changes.delivered(&object(id)).await.unwrap()
    }
}

fn known(is_confirmed: bool) -> Option<Known> {
    Some(Known {
        relationships: relationships(),
        is_confirmed,
    })
}

/// Of the document "d".
fn relationships() -> BTreeSet<Relationship> {
    let folder = ObjectRef::new(ObjectType::Folder, "f");
    [
        Relationship::role(object("d"), Role::Annotator, &bob()),
        Relationship::parent(object("d"), folder),
    ]
    .into()
}

#[tokio::test]
async fn a_claimed_object_is_nobody_elses_until_the_lease_ends() {
    for queue in Queue::all().await {
        assert_eq!(queue.claim("a", 0).await, None);
        queue.change("d").await;
        let claim = queue.claim("a", 0).await.unwrap();
        assert_eq!((&claim.object, claim.attempts), (&object("d"), 1));
        assert_eq!(queue.claim("b", 0).await, None);

        // The second relay takes over after a minute, and the first can do no harm.
        let next = queue.claim("b", 1).await.unwrap();
        assert_eq!((next.version, next.attempts), (claim.version, 2));
        let (changes, all) = (&queue.changes, relationships());
        let remembered = changes.remember(&claim, &all, minutes_later(9)).await;
        assert!(!remembered.unwrap());
        assert!(!queue.finish(&claim, &all).await);
        changes.postpone(&claim, now(), "x").await.unwrap();
        assert_eq!(queue.delivered("d").await, None);
        assert_eq!(queue.claim("c", 1).await, None);

        let until = minutes_later(5);
        assert!(changes.remember(&next, &all, until).await.unwrap());
        assert_eq!(queue.delivered("d").await, known(false));
        assert_eq!(queue.claim("c", 4).await, None);
        assert!(queue.finish(&next, &all).await);
        assert_eq!(queue.claim("c", 9).await, None);
        assert_eq!(queue.delivered("d").await, known(true));
    }
}

/// The row of a finished object may come back with the same version.
#[tokio::test]
async fn an_old_claim_does_not_finish_a_later_change() {
    for queue in Queue::all().await {
        queue.change("d").await;
        let old = queue.claim("a", 0).await.unwrap();
        let next = queue.claim("b", 1).await.unwrap();
        assert!(queue.finish(&next, &BTreeSet::new()).await);
        queue.change("d").await;
        assert!(!queue.finish(&old, &relationships()).await);
        let again = queue.claim("c", 1).await.unwrap();
        assert_eq!((again.version, again.attempts), (old.version, 1));
    }
}

#[tokio::test]
async fn an_object_that_changed_meanwhile_stays_queued() {
    for queue in Queue::all().await {
        queue.change("d").await;
        let claim = queue.claim("a", 0).await.unwrap();
        queue.change("d").await;
        // The lease goes on.
        assert_eq!(queue.claim("b", 0).await, None);
        assert!(queue.finish(&claim, &relationships()).await);
        assert_eq!(queue.delivered("d").await, known(true));
        let again = queue.claim("b", 0).await.unwrap();
        assert!(again.version > claim.version);
        assert_eq!(again.attempts, 1);
        // An object without relationships needs no row.
        assert!(queue.finish(&again, &BTreeSet::new()).await);
        assert_eq!(queue.delivered("d").await, None);
    }
}

#[tokio::test]
async fn a_postponed_object_waits_for_its_time_or_the_next_change() {
    for queue in Queue::all().await {
        queue.change("d").await;
        let claim = queue.claim("a", 0).await.unwrap();
        let postpone = async |claim: &Claim| {
            let postponed = queue.changes.postpone(claim, minutes_later(5), "down");
            postponed.await.unwrap();
        };
        postpone(&claim).await;
        assert_eq!(queue.claim("b", 4).await, None);
        let claim = queue.claim("b", 5).await.unwrap();
        assert_eq!(claim.attempts, 2);
        postpone(&claim).await;
        assert_eq!(queue.changes.waiting().await.unwrap().attempts, 2);
        queue.change("d").await;
        assert_eq!(queue.claim("c", 0).await.unwrap().attempts, 3);
        if let Some(db) = &queue.database {
            let error = db.text("SELECT last_error FROM access_changes").await;
            assert_eq!(error, "down");
        }
    }
}

/// Nobody has tried to deliver what changed during the failed attempt.
#[tokio::test]
async fn a_change_during_a_failed_attempt_does_not_wait() {
    for queue in Queue::all().await {
        queue.change("d").await;
        let claim = queue.claim("a", 0).await.unwrap();
        queue.change("d").await;
        let postponed = queue.changes.postpone(&claim, minutes_later(5), "down");
        postponed.await.unwrap();
        let next = queue.claim("b", 0).await.expect("the change is due");
        assert!(next.version > claim.version);
        let postponed = queue.changes.postpone(&next, minutes_later(5), "down");
        postponed.await.unwrap();
        assert_eq!(queue.claim("c", 4).await, None);
    }
}

#[tokio::test]
async fn objects_to_look_at_again_come_after_changes() {
    for queue in Queue::all().await {
        queue.change("d").await;
        let claim = queue.claim("a", 0).await.unwrap();
        queue.finish(&claim, &relationships()).await;
        queue.change("e").await;
        let both = [object("d"), object("e")];
        let queue_again = async || queue.changes.queue_again(&both).await.unwrap();
        assert_eq!(queue_again().await, 1);
        assert_eq!(queue_again().await, 0);
        // The graph is asked what it has.
        assert_eq!(queue.delivered("d").await, None);
        let waiting = queue.changes.waiting().await.unwrap();
        assert_eq!((waiting.changes, waiting.again), (1, 1));
        assert!(waiting.oldest_change.is_some());
        assert_eq!(queue.claim("a", 0).await.unwrap().object, object("e"));

        // A change of access makes it one of the others.
        queue.change("d").await;
        let waiting = queue.changes.waiting().await.unwrap();
        assert_eq!((waiting.changes, waiting.again), (2, 0));
        assert_eq!(queue.claim("b", 0).await.unwrap().object, object("d"));
    }
}

#[tokio::test]
async fn it_tells_which_of_some_objects_are_queued() {
    for queue in Queue::all().await {
        queue.change("d").await;
        queue.change("e").await;
        queue.changes.queue_again(&[object("f")]).await.unwrap();
        // Being delivered is not being done.
        queue.claim("a", 0).await.unwrap();
        let folder = ObjectRef::new(ObjectType::Folder, "e");
        let asked = [object("d"), object("f"), object("g"), folder];
        let mut queued = queue.changes.queued(&asked).await.unwrap();
        queued.sort_unstable();
        assert_eq!(queued, [object("d"), object("f")]);
        assert_eq!(queue.changes.queued(&[]).await.unwrap(), []);
    }
}

#[tokio::test]
async fn one_object_is_claimed_under_the_same_conditions() {
    for queue in Queue::all().await {
        queue.change("d").await;
        queue.change("e").await;
        let claim = async |id: &str, token: &str, minute: i64| {
            let (now, until) = (minutes_later(minute), minutes_later(minute + 1));
            let object = object(id);
            let claim = queue.changes.claim_object(&object, token, now, until);
            claim.await.unwrap()
        };
        assert_eq!(claim("nothing", "a", 0).await, None);
        let first = claim("e", "a", 0).await.unwrap();
        assert_eq!((&first.object, first.attempts), (&object("e"), 1));
        // Leased, also for the relay.
        assert_eq!(claim("e", "b", 0).await, None);
        assert_eq!(queue.claim("b", 0).await.unwrap().object, object("d"));
        assert_eq!(queue.claim("b", 0).await, None);
        let second = claim("e", "b", 1).await.unwrap();
        assert_eq!(second.attempts, 2);
        assert!(!queue.finish(&first, &relationships()).await);
        // Waiting for its next attempt.
        let postponed = queue.changes.postpone(&second, minutes_later(5), "down");
        postponed.await.unwrap();
        assert_eq!(claim("e", "a", 4).await, None);
        let third = claim("e", "a", 5).await.unwrap();
        assert!(queue.finish(&third, &relationships()).await);
        assert_eq!(claim("e", "a", 9).await, None);
    }
}

/// "type id" for each.
fn objects(names: &[&str]) -> Vec<ObjectRef> {
    let parse = |name: &&str| {
        let (kind, id) = name.split_once(' ').unwrap();
        ObjectRef::new(ObjectType::parse(kind).unwrap(), id)
    };
    names.iter().map(parse).collect()
}

/// In "ws-1" the folder "top" with "sub", and in that "team", which belongs to "ts-1".
fn nested_places() -> (Teamspace, [Folder; 3]) {
    let folder = |id: &str, teamspace: Option<&str>, parent: Option<&str>| Folder {
        id: id.into(),
        workspace_id: "ws-1".into(),
        tenant_id: "acme".into(),
        name: "Folder".into(),
        created_by: alice(),
        created_at: now(),
        teamspace_id: teamspace.map(Into::into),
        parent_folder_id: parent.map(Into::into),
        owner_id: alice(),
    };
    let folders = [
        folder("top", None, None),
        folder("sub", None, Some("top")),
        folder("team", Some("ts-1"), Some("sub")),
    ];
    let teamspace = Teamspace {
        id: "ts-1".into(),
        workspace_id: "ws-1".into(),
        tenant_id: "acme".into(),
        name: "Team".into(),
        icon: "T".into(),
        created_by: alice(),
        created_at: now(),
    };
    (teamspace, folders)
}

/// What a change of `changed` concerns, in both adapters.
async fn assert_changing(changed: &[&str], expected: &[&str]) {
    let asked = objects(&[
        "workspace ws-1",
        "workspace ws-2",
        "teamspace ts-1",
        "folder top",
        "folder sub",
        "folder team",
        "folder gone",
        "document loose",
    ]);
    let (changed, expected) = (objects(changed), objects(expected));
    let expected: HashSet<_> = expected.into_iter().collect();
    assert_eq!(changing_in_memory(&changed, &asked).await, expected);
    if let Some(changing) = changing_in_postgres(&changed, &asked).await {
        assert_eq!(changing, expected);
    }
}

async fn changing_in_memory(changed: &[ObjectRef], asked: &[ObjectRef]) -> HashSet<ObjectRef> {
    let (teamspace, folders) = nested_places();
    let folder_rows = Arc::new(MemoryFolders::default());
    let teamspaces = Arc::new(MemoryTeamspaces::default());
    teamspaces.add(&teamspace).await.unwrap();
    for folder in &folders {
        folder_rows.add(folder).await.unwrap();
    }
    let memory = MemoryAccessChanges::of(
        Arc::new(MemoryWorkspaces::default()),
        teamspaces,
        folder_rows,
        Arc::new(MemoryDocuments::default()),
    );
    for object in changed {
        memory.queue(object.clone(), now());
    }
    memory.changing(asked).await.unwrap()
}

async fn changing_in_postgres(
    changed: &[ObjectRef],
    asked: &[ObjectRef],
) -> Option<HashSet<ObjectRef>> {
    let (teamspace, folders) = nested_places();
    let db = TestDatabase::create().await?;
    db.sql(
        "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
         VALUES ('ws-1', 'acme', 'WS', 'alice', now())",
    )
    .await;
    PostgresTeamspaces(db.clone())
        .add(&teamspace)
        .await
        .unwrap();
    for folder in &folders {
        PostgresFolders(db.clone()).add(folder).await.unwrap();
    }
    db.sql("DELETE FROM access_changes").await;
    let changes = PostgresAccessChanges(db.clone());
    for object in changed {
        let (kind, id) = (object.kind.as_str(), &object.id);
        db.sql(&format!(
            "SELECT queue_access_changes('{kind}', ARRAY['{id}'])"
        ))
        .await;
    }
    Some(changes.changing(asked).await.unwrap())
}

#[tokio::test]
async fn objects_to_look_at_again_are_not_changing() {
    for queue in Queue::all().await {
        let (changes, asked) = (&queue.changes, [object("d"), object("e")]);
        assert!(changes.changing(&asked).await.unwrap().is_empty());
        changes.queue_again(&asked).await.unwrap();
        assert!(changes.changing(&asked).await.unwrap().is_empty());
        queue.change("e").await;
        let changing = changes.changing(&asked).await.unwrap();
        assert_eq!(changing, [object("e")].into());
        assert!(changes.changing(&[]).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_change_concerns_what_is_below_it() {
    let below_workspace = ["workspace ws-1", "teamspace ts-1", "folder team"];
    assert_changing(&["workspace ws-1"], &below_workspace).await;
    assert_changing(&["teamspace ts-1"], &below_workspace[1..]).await;
    let folders = ["folder top", "folder sub", "folder team"];
    assert_changing(&["folder top"], &folders).await;
    assert_changing(&["folder sub"], &folders[1..]).await;
    assert_changing(&["document loose"], &["document loose"]).await;
    // Its row is not there any more.
    assert_changing(&["folder gone", "document other"], &["folder gone"]).await;
}

#[tokio::test]
async fn one_process_at_a_time_has_the_turn_to_compare() {
    for queue in Queue::all().await {
        let turn = async || queue.changes.comparison_turn().await.unwrap();
        let first = turn().await;
        assert!(first.is_some() && turn().await.is_none());
        drop(first);
        let again = async {
            while turn().await.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let again = tokio::time::timeout(Duration::from_secs(5), again).await;
        again.expect("the turn ends with its value");
    }
}

/// Also what was deleted after something was delivered for it.
#[tokio::test]
async fn every_object_is_listed_in_pages() {
    let Some(db) = places().await else { return };
    let changes = PostgresAccessChanges(db.clone());
    db.sql(
        "INSERT INTO access_delivered VALUES
             ('document', 'gone', '[]', true), ('document', 'loose', '[]', true),
             ('folder', 'gone', '[]', true)",
    )
    .await;
    let page = async |kind, after: Option<&str>| changes.objects(kind, after, 2).await.unwrap();
    let kind = ObjectType::Document;
    assert_eq!(page(kind, None).await, ["d-own", "d-sub"]);
    assert_eq!(page(kind, Some("d-sub")).await, ["d-top", "gone"]);
    assert_eq!(page(kind, Some("gone")).await, ["loose"]);
    assert!(page(kind, Some("loose")).await.is_empty());
    assert_eq!(page(ObjectType::Folder, None).await, ["gone", "own"]);
    assert_eq!(page(ObjectType::Teamspace, None).await, ["ts-1", "ts-2"]);
    assert_eq!(page(ObjectType::Workspace, None).await, ["ws-1"]);
}

/// This holds many rows of the queue. If it waited for a user who waits for it, PostgreSQL
/// would fail one of them.
#[tokio::test]
async fn queuing_many_objects_does_not_disturb_a_change() {
    let Some(db) = places().await else { return };
    let changes = PostgresAccessChanges(db.clone());
    // "loose" comes last, so the other rows are held already when it is waited for.
    let of_user = db.sql(
        "BEGIN;
         UPDATE documents SET owner_id = 'bob' WHERE id = 'loose';
         SELECT pg_sleep(0.5);
         UPDATE documents SET owner_id = 'bob' WHERE id = 'd-own';
         COMMIT;",
    );
    let again = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let all = ["d-own", "d-sub", "d-top", "loose"].map(object);
        changes.queue_again(&all).await.unwrap()
    };
    let ((), queued) = tokio::join!(of_user, again);
    assert_eq!(queued, 2);
    let waiting = changes.waiting().await.unwrap();
    assert_eq!((waiting.changes, waiting.again), (2, 2));
}

/// Two relays ask at the same time and get different objects.
#[tokio::test]
async fn relays_do_not_wait_for_each_other() {
    let Some(db) = places().await else { return };
    db.sql("SELECT queue_access_changes('document', ARRAY['d-own', 'd-sub', 'd-top', 'loose'])")
        .await;
    let changes = PostgresAccessChanges(db.clone());
    let until = now() + TimeDelta::minutes(1);
    let claims = tokio::join!(
        changes.claim("a", now(), until),
        changes.claim("b", now(), until),
        changes.claim("c", now(), until),
        changes.claim("d", now(), until),
    );
    let claims = [claims.0, claims.1, claims.2, claims.3];
    let objects = claims.map(|claim| claim.unwrap().unwrap().object.id);
    let objects: BTreeSet<_> = objects.into_iter().collect();
    assert_eq!(objects.len(), 4);
}

/// Adds the places of `nested_places`, and to them items of other workspaces, as they are
/// from before places were checked: in the folder "sub" the folder "stray" of "ws-2" with a
/// document of "ws-3", and in the teamspace a document of "ws-4". One in the trash does not
/// count.
async fn add_strays(
    teamspaces: &dyn TeamspaceRepository,
    folders: &dyn FolderRepository,
    documents: &dyn DocumentRepository,
) {
    let (teamspace, places) = nested_places();
    teamspaces.add(&teamspace).await.unwrap();
    let stray = Folder {
        id: "stray".into(),
        workspace_id: "ws-2".into(),
        ..places[1].clone()
    };
    let stray = Folder {
        parent_folder_id: Some("sub".into()),
        ..stray
    };
    for folder in places.iter().chain([&stray]) {
        folders.add(folder).await.unwrap();
    }
    for (id, workspace, folder, teamspace, trashed) in [
        ("in-stray", "ws-3", Some("stray"), None, false),
        ("in-team", "ws-4", None, Some("ts-1"), false),
        ("gone", "ws-5", Some("top"), None, true),
    ] {
        let document = Document {
            workspace_id: workspace.into(),
            folder_id: folder.map(Into::into),
            teamspace_id: teamspace.map(Into::into),
            trashed,
            ..document(id)
        };
        documents.add(&document).await.unwrap();
    }
}

/// Every workspace in which a change of access may matter has to be told.
#[tokio::test]
async fn the_workspaces_of_what_is_inside_are_found() {
    let (teamspaces, documents) = (Arc::default(), Arc::<MemoryDocuments>::default());
    let folders = Arc::new(MemoryFolders::of(documents.clone()));
    let (teamspaces, workspaces): (Arc<MemoryTeamspaces>, _) = (teamspaces, Arc::default());
    add_strays(&*teamspaces, &*folders, &*documents).await;
    let memory = MemoryAccessChanges::of(workspaces, teamspaces, folders, documents);
    let mut adapters: Vec<Box<dyn AccessChanges>> = vec![Box::new(memory)];
    // It is dropped with this.
    let db = TestDatabase::create().await;
    if let Some(db) = &db {
        db.sql(
            "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
             SELECT 'ws-' || n, 'acme', 'WS', 'alice', now() FROM generate_series(1, 5) AS n",
        )
        .await;
        let rows = || (**db).clone();
        let (teamspaces, folders) = (PostgresTeamspaces(rows()), PostgresFolders(rows()));
        add_strays(&teamspaces, &folders, &PostgresDocuments(rows())).await;
        adapters.push(Box::new(PostgresAccessChanges(rows())));
    }
    for changes in &adapters {
        for (object, expected) in [
            // What a folder is given does not depend on its teamspace.
            ("folder top", &["ws-1", "ws-2", "ws-3"][..]),
            ("folder stray", &["ws-2", "ws-3"]),
            ("folder gone", &[]),
            // Its own folder "team", and not what is in that.
            ("teamspace ts-1", &["ws-1", "ws-4"]),
            ("workspace ws-1", &["ws-1", "ws-4"]),
            ("workspace ws-2", &[]),
            ("document in-stray", &[]),
        ] {
            let mut found = changes
                .workspaces_inside(&objects(&[object])[0])
                .await
                .unwrap();
            found.sort();
            let found: Vec<_> = found.iter().map(|id| id.as_str()).collect();
            assert_eq!(found, expected, "{object}");
        }
    }
}
