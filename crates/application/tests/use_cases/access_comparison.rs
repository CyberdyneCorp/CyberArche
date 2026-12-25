//! Decisions of the local rules compared with those of the relationship graph, as requests
//! make them and for everybody at once (relationship-permissions spec).

use crate::random_rows::deliver_changes;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::authz::{AccessComparison, AccessControl, BothRules, ComparisonReport};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::{
    FixedClock, MemoryAccessChanges, MemoryComments, MemoryDocuments, MemoryFolders,
    MemoryMemberships, MemoryNotifications, MemoryPreferences, MemoryRelationships,
    MemoryShareLinks, MemoryTeamspaces, MemoryWorkspaces, SequentialIds,
};
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipError, RelationshipResult, Relationships,
};
use cyberarche_application::ports::repositories::WorkspaceRepository;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncState};
use cyberarche_application::use_cases::access_verify::{AccessVerify, Verification};
use cyberarche_application::use_cases::notifications::NotificationDispatcher;
use cyberarche_application::use_cases::org_directory::OrgDirectoryUseCases;
use cyberarche_application::use_cases::sharing::SharingUseCases;
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::{FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use cyberarche_domain::workspaces::Workspace;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, registry};

const AT: DateTime<Utc> = DateTime::UNIX_EPOCH;
const ANA: &str = "00000000-0000-4000-8000-00000000000a";
const BO: &str = "00000000-0000-4000-8000-00000000000b";
/// Has no role in any row.
const CY: &str = "00000000-0000-4000-8000-00000000000c";

thread_local! {
    /// The levels of what the evaluators logged in this thread, which is that of one test.
    static LOGGED: RefCell<Vec<Level>> = const { RefCell::new(Vec::new()) };
}

/// Set for all threads. A subscriber of one thread alone misses events that another
/// thread, running a test without one, was the first to report.
struct Logged;

impl<S: Subscriber> Layer<S> for Logged {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        if metadata
            .target()
            .starts_with("cyberarche_application::authz")
        {
            LOGGED.with_borrow_mut(|logged| logged.push(*metadata.level()));
        }
    }
}

/// The graph, which can be slow or fail to decide.
#[derive(Default)]
struct Service {
    graph: MemoryRelationships,
    delay_ms: AtomicU64,
    is_down: AtomicBool,
    is_refused: AtomicBool,
    /// So many objects are not read before it works again.
    unread: AtomicUsize,
    calls: AtomicUsize,
}

#[async_trait]
impl Relationships for Service {
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        self.graph.write(batch).await
    }

    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        sleep(Duration::from_millis(self.delay_ms.load(Ordering::SeqCst))).await;
        if self.is_down.load(Ordering::SeqCst) {
            return Err(RelationshipError::Unavailable("down".into()));
        }
        if self.is_refused.load(Ordering::SeqCst) {
            return Err(RelationshipError::NotPermitted("no rebac:check".into()));
        }
        self.graph.check_bulk(user, checks).await
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        let unread = self.unread.load(Ordering::SeqCst);
        if unread > 0 {
            self.unread.store(unread - 1, Ordering::SeqCst);
            return Err(RelationshipError::Unavailable("down".into()));
        }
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

/// The workspaces "w-1" and "w-2" of acme. In "w-1" ana is a viewer. It has the teamspace
/// "t" with bo as editor, in it the folder "f", and in that the documents "d-0" to "d-9".
/// In "w-2" is the private document "far" of bo.
struct Setup {
    service: Arc<Service>,
    workspaces: Arc<MemoryWorkspaces>,
    rows: AccessRows,
    changes: Arc<MemoryAccessChanges>,
    relay: AccessSync,
    local: AccessControl,
    comparison: Arc<AccessComparison>,
    access: AccessControl,
    _running: JoinSet<()>,
}

fn document(id: &str, workspace: &str) -> Document {
    let new = NewDocument {
        id: id.into(),
        workspace_id: workspace.into(),
        tenant_id: "acme".into(),
        title: "Secret title".into(),
        parent_id: None,
        position: 0,
        created_by: BO.into(),
        created_at: AT,
        teamspace_id: (workspace == "w-1").then(|| "t".into()),
        collection_id: None,
    };
    Document {
        folder_id: (workspace == "w-1").then(|| "f".into()),
        ..Document::create(new).unwrap()
    }
}

fn documents() -> Vec<Document> {
    let ids = (0..10).map(|number| format!("d-{number}"));
    ids.map(|id| document(&id, "w-1")).collect()
}

fn folder() -> Folder {
    Folder {
        id: "f".into(),
        workspace_id: "w-1".into(),
        tenant_id: "acme".into(),
        name: "Folder".into(),
        created_by: BO.into(),
        created_at: AT,
        teamspace_id: Some("t".into()),
        parent_folder_id: None,
        owner_id: BO.into(),
    }
}

fn teamspace() -> Teamspace {
    Teamspace {
        id: "t".into(),
        workspace_id: "w-1".into(),
        tenant_id: "acme".into(),
        name: "Team".into(),
        icon: "T".into(),
        created_by: BO.into(),
        created_at: AT,
    }
}

fn reading(user: &str) -> CallerContext {
    CallerContext::new(user, "acme")
}

fn changing(user: &str) -> CallerContext {
    CallerContext {
        is_changing: true,
        ..reading(user)
    }
}

impl Setup {
    /// So many of 100 decisions are compared.
    async fn new(percent: u8) -> Self {
        let workspaces = Arc::new(MemoryWorkspaces::default());
        let memberships = Arc::new(MemoryMemberships::default());
        let teamspaces = Arc::new(MemoryTeamspaces::default());
        let documents = Arc::new(MemoryDocuments::default());
        let folders = Arc::new(MemoryFolders::of(documents.clone()));
        let changes = Arc::new(MemoryAccessChanges::of(
            workspaces.clone(),
            teamspaces.clone(),
            folders.clone(),
            documents.clone(),
        ));
        let rows = AccessRows {
            memberships: memberships.clone(),
            teamspaces: teamspaces.clone(),
            folders: folders.clone(),
            documents,
        };
        let service = Arc::new(Service::default());
        service.write_model(access_model()).await.unwrap();
        let clock = Arc::new(FixedClock::default());
        let relay = AccessSync {
            changes: changes.clone(),
            rows: rows.clone(),
            relationships: service.clone(),
            clock: clock.clone(),
            ids: Arc::new(SequentialIds::default()),
            state: SyncState::default(),
        };
        let links = Arc::new(MemoryShareLinks::default());
        let local = AccessControl::new(memberships, teamspaces, links, folders, clock);
        let both = BothRules::new(rows.clone(), service.clone(), changes.clone());
        let comparison = Arc::new(AccessComparison::new(both, percent));
        let mut running = JoinSet::new();
        for _ in 0..2 {
            let comparison = comparison.clone();
            running.spawn(async move { comparison.compare_notes().await });
        }
        let again = comparison.clone();
        running.spawn(async move { again.look_again().await });
        let setup = Self {
            access: local.clone().compared_by(comparison.clone()),
            service,
            workspaces,
            rows,
            changes,
            relay,
            local,
            comparison,
            _running: running,
        };
        setup.add_rows().await;
        deliver_changes(&setup.relay).await;
        setup
    }

    async fn add_rows(&self) {
        for id in ["w-1", "w-2"] {
            let workspace = Workspace {
                id: id.into(),
                tenant_id: "acme".into(),
                name: "WS".into(),
                created_by: BO.into(),
                created_at: AT,
                rag_project_slug: None,
            };
            self.workspaces.add(&workspace).await.unwrap();
        }
        self.join_workspace(ANA, Role::Viewer).await;
        self.rows.teamspaces.add(&teamspace()).await.unwrap();
        let member = TeamspaceMembership {
            teamspace_id: "t".into(),
            user_id: BO.into(),
            role: Role::Editor,
            granted_at: AT,
        };
        self.rows.teamspaces.add_member(&member).await.unwrap();
        self.rows.folders.add(&folder()).await.unwrap();
        for document in documents().iter().chain([&document("far", "w-2")]) {
            self.rows.documents.add(document).await.unwrap();
        }
    }

    async fn join_workspace(&self, user: &str, role: Role) {
        let member = WorkspaceMembership {
            workspace_id: "w-1".into(),
            user_id: user.into(),
            role,
            granted_at: AT,
        };
        let memberships = &self.rows.memberships;
        memberships.add_workspace_member(&member).await.unwrap();
    }

    async fn grant_folder(&self, role: Role) {
        let grant = FolderGrant {
            folder_id: "f".into(),
            user_id: ANA.into(),
            role,
            granted_by: BO.into(),
            granted_at: AT,
        };
        self.rows.folders.add_grant(&grant).await.unwrap();
    }

    /// Takes a relationship out of the graph behind the back of the relay.
    async fn lose(&self, object: ObjectRef, role: Role, user: &str) {
        let batch = RelationshipBatch {
            deletes: vec![Relationship::role(object, role, &user.into())],
            ..RelationshipBatch::default()
        };
        self.service.write(&batch).await.unwrap();
    }

    /// Puts a relationship into the graph that no row calls for.
    async fn slip_in(&self, relationship: Relationship) {
        let batch = RelationshipBatch {
            writes: vec![relationship],
            ..RelationshipBatch::default()
        };
        self.service.write(&batch).await.unwrap();
    }

    /// Decides about the document "d-0".
    async fn role(&self, caller: &CallerContext) -> Option<Role> {
        let role = self.access.document_role(caller, &documents()[0]).await;
        role.unwrap()
    }

    /// What was counted, once everything is compared.
    async fn report(&self) -> ComparisonReport {
        sleep(Duration::from_secs(60)).await;
        ComparisonReport {
            slowest: Duration::ZERO,
            ..self.comparison.take_report()
        }
    }

    async fn verify(&self) -> Verification {
        let changes = self.changes.clone();
        let verify = AccessVerify {
            both: BothRules::new(self.rows.clone(), self.service.clone(), changes),
            workspaces: self.workspaces.clone(),
        };
        verify.run().await.unwrap()
    }
}

fn on(kind: ObjectType, id: &str) -> ObjectRef {
    ObjectRef::new(kind, id)
}

#[tokio::test(start_paused = true)]
async fn every_kind_of_decision_is_compared() {
    let setup = Setup::new(100).await;
    let (access, ana) = (&setup.access, reading(ANA));
    let role = access.workspace_role(&ana, &"w-1".into()).await;
    assert_eq!(role.unwrap(), Some(Role::Viewer));
    let team = teamspace();
    let entered = access.require_teamspace(&ana, &team, Role::Viewer).await;
    entered.unwrap();
    access.folder_role(&ana, &folder()).await.unwrap();
    access.document_role(&ana, &documents()[0]).await.unwrap();
    let listed = access.visible(&reading(BO), documents()).await.unwrap();
    assert_eq!(listed.len(), 10);
    let expected = ComparisonReport {
        equal: 5,
        single: 4,
        single_fast: 4,
        ..ComparisonReport::default()
    };
    assert_eq!(setup.report().await, expected);
    assert!(setup.report().await.is_empty());
}

/// Whatever is asked for people of another organization, nothing leaves the process.
#[tokio::test(start_paused = true)]
async fn nothing_is_asked_about_another_organization() {
    let setup = Setup::new(100).await;
    let mallory = CallerContext::new(ANA, "globex");
    let access = &setup.access;
    access
        .document_role(&mallory, &documents()[0])
        .await
        .unwrap();
    access.folder_role(&mallory, &folder()).await.unwrap();
    access.visible(&mallory, documents()).await.unwrap();
    assert!(setup.report().await.is_empty());
    assert_eq!(setup.service.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn requests_for_changes_are_always_compared_and_others_by_chance() {
    let setup = Setup::new(0).await;
    for _ in 0..50 {
        setup.role(&reading(ANA)).await;
    }
    assert!(setup.report().await.is_empty());
    for _ in 0..50 {
        setup.role(&changing(ANA)).await;
    }
    assert_eq!(setup.report().await.equal, 50);

    let setup = Setup::new(10).await;
    for _ in 0..2_000 {
        setup.role(&reading(ANA)).await;
    }
    let compared = setup.report().await.equal;
    assert!((100..=320).contains(&compared), "{compared}");
}

/// Spec scenario "The graph differs".
#[tokio::test(start_paused = true)]
async fn a_difference_is_counted_and_changes_no_answer() {
    let setup = Setup::new(100).await;
    let workspace = on(ObjectType::Workspace, "w-1");
    setup.lose(workspace, Role::Viewer, ANA).await;
    let (access, ana) = (&setup.access, reading(ANA));
    let document = &documents()[0];
    let opened = access.require_document(&ana, document, Role::Viewer).await;
    assert_eq!(opened.unwrap(), Role::Viewer);
    let listed = access.visible(&ana, documents()).await.unwrap();
    assert_eq!(listed.len(), 10);
    let expected = ComparisonReport {
        different: 2,
        differences: 11,
        single: 1,
        single_fast: 1,
        ..ComparisonReport::default()
    };
    assert_eq!(setup.report().await, expected);
}

/// What a list asks for is only whether something may be read, so a weaker role that still
/// allows it makes no difference there.
#[tokio::test(start_paused = true)]
async fn only_what_was_asked_for_is_compared() {
    let setup = Setup::new(100).await;
    setup.grant_folder(Role::Editor).await;
    let ana = reading(ANA);
    setup.access.visible(&ana, documents()).await.unwrap();
    assert_eq!(setup.report().await.equal, 1);
    let one = setup.access.document_role(&ana, &documents()[0]).await;
    assert_eq!(one.unwrap(), Some(Role::Editor));
    assert_eq!(setup.report().await.different, 1);
}

#[tokio::test(start_paused = true)]
async fn a_change_that_is_delivered_by_the_second_look_is_no_difference() {
    let setup = Setup::new(100).await;
    setup.grant_folder(Role::Editor).await;
    let role = setup.role(&changing(ANA)).await;
    assert_eq!(role, Some(Role::Editor));
    sleep(Duration::from_secs(1)).await;
    assert_eq!(deliver_changes(&setup.relay).await, 1);
    let report = setup.report().await;
    assert_eq!((report.equal, report.different), (1, 0));
}

/// The change may be on the item or on anything that gives access to it.
#[tokio::test(start_paused = true)]
async fn while_a_change_is_queued_there_is_no_difference() {
    let queued = [
        (ObjectType::Document, "d-0", 1),
        (ObjectType::Folder, "f", 1),
        (ObjectType::Teamspace, "t", 1),
        (ObjectType::Workspace, "w-1", 1),
        // This one gives no access to it.
        (ObjectType::Workspace, "w-2", 0),
    ];
    for (kind, id, unsettled) in queued {
        let setup = Setup::new(100).await;
        setup.grant_folder(Role::Editor).await;
        setup.changes.queue(on(kind, id), AT);
        setup.role(&reading(ANA)).await;
        let report = setup.report().await;
        let counted = (report.unsettled, report.different);
        assert_eq!(counted, (unsettled, 1 - unsettled), "{id}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_item_that_is_deleted_meanwhile_is_no_difference() {
    let setup = Setup::new(100).await;
    setup.grant_folder(Role::Editor).await;
    let document = &documents()[0];
    let role = setup.access.document_role(&changing(ANA), document).await;
    role.unwrap();
    let stored = &setup.rows.documents;
    let trashed = stored.set_trashed(document, true, AT).await.unwrap();
    stored.purge(&trashed).await.unwrap();
    let report = setup.report().await;
    assert_eq!((report.unsettled, report.different), (1, 0));
}

/// Spec scenario "Pyloros is slow", and one that fails. No time passes for the caller.
#[tokio::test(start_paused = true)]
async fn a_slow_or_failing_graph_changes_neither_answers_nor_their_time() {
    for (delay_ms, is_down) in [(5_000, false), (0, true), (900, true)] {
        let setup = Setup::new(100).await;
        setup.service.delay_ms.store(delay_ms, Ordering::SeqCst);
        setup.service.is_down.store(is_down, Ordering::SeqCst);
        let started = Instant::now();
        for user in [ANA, BO, "nobody"] {
            for caller in [reading(user), changing(user)] {
                let mut answers = Vec::new();
                for access in [&setup.local, &setup.access] {
                    let all = documents();
                    let one = access.document_role(&caller, &all[0]).await.unwrap();
                    let roles = access.document_roles(&caller, &all).await.unwrap();
                    let folders = vec![folder()];
                    let folders = access.visible_folders(&caller, folders).await.unwrap();
                    let listed = access.visible(&caller, all).await.unwrap();
                    answers.push((one, roles, folders, listed));
                }
                assert_eq!(answers[0], answers[1]);
            }
        }
        assert_eq!(started.elapsed(), Duration::ZERO);
        let report = setup.report().await;
        assert_eq!((report.no_answer, report.different), (24, 0));
        assert_eq!(report.single, 0);
    }
}

/// 10,000 objects can wait. A single list counts by its length.
#[tokio::test(start_paused = true)]
async fn a_slow_graph_does_not_pile_up_work() {
    let setup = Setup::new(100).await;
    setup.service.delay_ms.store(5_000, Ordering::SeqCst);
    let ana = reading(ANA);
    let list: Vec<_> = documents().into_iter().cycle().take(1_000).collect();
    for _ in 0..500 {
        let listed = setup.access.visible(&ana, list.clone()).await.unwrap();
        assert_eq!(listed.len(), list.len());
    }
    let report = setup.report().await;
    assert_eq!((report.dropped, report.no_answer), (490, 10));

    // There is room again, also for a list that is longer than all of it.
    let list: Vec<_> = documents().into_iter().cycle().take(20_000).collect();
    setup.service.delay_ms.store(0, Ordering::SeqCst);
    setup.access.visible(&ana, list).await.unwrap();
    assert_eq!(setup.report().await.equal, 1);
}

#[tokio::test(start_paused = true)]
async fn verifying_compares_everybody_with_everything() {
    let setup = Setup::new(0).await;
    let result = setup.verify().await;
    assert!(result.is_passed(), "{result:?}");
    // In "w-1" are 13 objects and in "w-2" 2. Bo has access in both.
    let counted = (result.people, result.objects);
    assert_eq!(counted, (2, 15));
    assert_eq!((result.pairs, result.pairs_elsewhere), (28, 2));
}

#[tokio::test(start_paused = true)]
async fn verifying_finds_what_the_graph_lacks_and_what_it_has_too_much() {
    let setup = Setup::new(0).await;
    let team = on(ObjectType::Teamspace, "t");
    setup.lose(team.clone(), Role::Editor, BO).await;
    let far = on(ObjectType::Document, "far");
    let role = Relationship::role(far.clone(), Role::Viewer, &ANA.into());
    setup.slip_in(role).await;
    let result = setup.verify().await;
    assert!(!result.is_passed());
    // The teamspace, the folder and the documents of bo.
    assert_eq!(result.differences.len(), 13);
    let (user, extra) = &result.differences[0];
    assert_eq!((user.as_str(), &extra.object), (ANA, &far));
    assert_eq!((extra.local, extra.graph), (None, Some(Role::Viewer)));
    assert_eq!(extra.sources, []);
    let lacking = |(user, difference): &&(UserId, _)| {
        let difference: &cyberarche_application::authz::Difference = difference;
        user.as_str() == BO && difference.object == on(ObjectType::Document, "d-3")
    };
    let (_, lacking) = result.differences.iter().find(lacking).unwrap();
    assert_eq!((lacking.local, lacking.graph), (Some(Role::Editor), None));
    assert_eq!(lacking.sources, [(Role::Editor, team)]);
    assert_eq!(lacking.sources(), "editor of teamspace t");
}

#[tokio::test(start_paused = true)]
async fn verifying_needs_an_empty_queue_and_answers() {
    let setup = Setup::new(0).await;
    setup.changes.queue(on(ObjectType::Folder, "f"), AT);
    let result = setup.verify().await;
    assert_eq!((result.queued, result.pairs), (1, 0));
    assert!(!result.is_passed());
    setup.relay.deliver_waiting().await.unwrap();

    setup.service.is_down.store(true, Ordering::SeqCst);
    let result = setup.verify().await;
    assert!(!result.is_passed());
    assert_eq!((result.unanswered.len(), result.differences.len()), (30, 0));
}

/// Pyloros refuses to look up an id that is no UUID, so nobody can sign in with it.
#[tokio::test(start_paused = true)]
async fn verifying_names_the_people_that_cannot_have_an_account() {
    let setup = Setup::new(0).await;
    setup.join_workspace("old-user", Role::Owner).await;
    deliver_changes(&setup.relay).await;
    let result = setup.verify().await;
    assert_eq!(result.not_accounts, ["old-user".into()]);
    assert!(result.is_passed());
    assert_eq!(result.people, 2);
}

/// Regression: people were taken only from the rows, so somebody whose removal did not
/// reach the graph was not compared.
#[tokio::test(start_paused = true)]
async fn verifying_finds_people_whom_only_the_graph_knows() {
    let setup = Setup::new(0).await;
    let workspace = on(ObjectType::Workspace, "w-1");
    let role = Relationship::role(workspace.clone(), Role::Owner, &CY.into());
    setup.slip_in(role).await;
    let result = setup.verify().await;
    assert_eq!(result.people, 3);
    // Everything in "w-1".
    assert_eq!(result.differences.len(), 13);
    let (user, extra) = &result.differences[0];
    assert_eq!((user.as_str(), &extra.object), (CY, &workspace));
    assert_eq!((extra.local, extra.graph), (None, Some(Role::Owner)));
}

/// The folder has no row, so nothing but the document leads to it.
#[tokio::test(start_paused = true)]
async fn verifying_follows_the_graph_to_what_has_no_row() {
    let setup = Setup::new(0).await;
    let (gone, document) = (
        on(ObjectType::Folder, "gone"),
        on(ObjectType::Document, "far"),
    );
    let role = Relationship::role(gone.clone(), Role::Editor, &CY.into());
    setup.slip_in(role).await;
    let place = Relationship::parent(document.clone(), gone);
    setup.slip_in(place).await;
    let result = setup.verify().await;
    let [(user, extra)] = &result.differences[..] else {
        panic!("{result:?}");
    };
    assert_eq!((user.as_str(), &extra.object), (CY, &document));
    assert_eq!((extra.local, extra.graph), (None, Some(Role::Editor)));
}

/// Regression: an item in a folder of another workspace was compared only by chance for
/// the people who have access through the folder.
#[tokio::test(start_paused = true)]
async fn verifying_compares_items_that_are_in_a_folder_of_another_workspace() {
    let setup = Setup::new(0).await;
    setup.grant_folder(Role::Editor).await;
    let misplaced = Document {
        folder_id: Some("f".into()),
        ..document("misplaced", "w-2")
    };
    let others = (0..300).map(|number| document(&format!("other-{number}"), "w-2"));
    for document in others.chain([misplaced]) {
        setup.rows.documents.add(&document).await.unwrap();
    }
    deliver_changes(&setup.relay).await;
    assert!(setup.verify().await.is_passed());

    let misplaced = on(ObjectType::Document, "misplaced");
    let batch = RelationshipBatch {
        deletes: vec![Relationship::parent(
            misplaced.clone(),
            on(ObjectType::Folder, "f"),
        )],
        ..RelationshipBatch::default()
    };
    setup.service.write(&batch).await.unwrap();
    let result = setup.verify().await;
    let [(user, lacking)] = &result.differences[..] else {
        panic!("{result:?}");
    };
    assert_eq!((user.as_str(), &lacking.object), (ANA, &misplaced));
    assert_eq!((lacking.local, lacking.graph), (Some(Role::Editor), None));
}

#[tokio::test(start_paused = true)]
async fn verifying_does_not_pass_when_relationships_cannot_be_read() {
    let setup = Setup::new(0).await;
    setup.service.unread.store(usize::MAX, Ordering::SeqCst);
    let result = setup.verify().await;
    assert_eq!((result.unread, result.differences.len()), (15, 0));
    assert!(!result.is_passed());

    // Each is tried again.
    setup.service.unread.store(3, Ordering::SeqCst);
    let result = setup.verify().await;
    assert!(result.is_passed(), "{result:?}");
}

/// Regression: every decision that the graph failed to make had a line of its own.
#[tokio::test(start_paused = true)]
async fn failures_that_last_are_logged_once_a_minute() {
    // Another test may have set it.
    let _ = tracing::subscriber::set_global_default(registry().with(Logged));
    let setup = Setup::new(100).await;
    for (failure, level) in [
        (&setup.service.is_refused, Level::ERROR),
        (&setup.service.is_down, Level::WARN),
    ] {
        LOGGED.take();
        failure.store(true, Ordering::SeqCst);
        for _ in 0..50 {
            setup.role(&changing(ANA)).await;
        }
        sleep(Duration::from_secs(30)).await;
        assert_eq!(LOGGED.take(), [level]);
        setup.role(&changing(ANA)).await;
        assert_eq!(setup.report().await.no_answer, 51);
        assert!(LOGGED.take().is_empty());
        setup.role(&changing(ANA)).await;
        assert_eq!(setup.report().await.no_answer, 1);
        assert_eq!(LOGGED.take(), [level]);
    }
}

/// Regression: the check whether a mentioned person may see the document was compared only
/// by chance.
#[tokio::test(start_paused = true)]
async fn the_checks_of_mentioned_people_are_compared() {
    let setup = Setup::new(0).await;
    let sharing = SharingUseCases {
        documents: setup.rows.documents.clone(),
        memberships: setup.rows.memberships.clone(),
        share_links: Arc::new(MemoryShareLinks::default()),
        comments: Arc::new(MemoryComments::default()),
        access: setup.access.clone(),
        clock: setup.relay.clock.clone(),
        ids: setup.relay.ids.clone(),
        notifications: Arc::new(NotificationDispatcher {
            notifications: Arc::new(MemoryNotifications::default()),
            preferences: Arc::new(MemoryPreferences::default()),
            channels: Vec::new(),
        }),
        org_directory: OrgDirectoryUseCases { directory: None },
    };
    let workspace = on(ObjectType::Workspace, "w-1");
    setup.lose(workspace, Role::Viewer, ANA).await;
    let body = format!("@[{ANA}] look");
    let (bo, document) = (changing(BO), "d-0".into());
    let comment = sharing.add_comment(&bo, &document, "block", &body);
    comment.await.unwrap();
    let report = setup.report().await;
    assert_eq!((report.equal, report.different), (1, 1));
}
