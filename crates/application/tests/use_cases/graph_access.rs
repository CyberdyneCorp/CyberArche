//! What the evaluator over the relationship graph asks, and what it makes of missing
//! answers (relationship-permissions spec). That it gives the same access as the local
//! rules is tested in `access_graph` and by running all use-case tests over it.

use crate::world::assert_fails;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::authz::{AccessControl, AccessNews};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::{
    FixedClock, MemoryAccessChanges, MemoryBus, MemoryDocuments, MemoryFolders, MemoryMemberships,
    MemoryShareLinks, MemoryTeamspaces, MemoryWorkspaces, SequentialIds,
};
use cyberarche_application::ports::access_changes::AccessChanges;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipError, RelationshipResult, Relationships,
};
use cyberarche_application::ports::repositories::MembershipRepository;
use cyberarche_application::ports::sharing::ShareLinkRepository;
use cyberarche_application::ports::teamspaces::TeamspaceRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::access_delivery::AccessDelivery;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncState};
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission, Relationship};
use cyberarche_domain::sharing::{ShareLink, ShareLinkOpening, SharePermission};
use cyberarche_domain::teamspaces::Teamspace;
use std::collections::{BTreeSet, HashMap};
use std::slice::from_ref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{Instant, sleep};

const AT: DateTime<Utc> = DateTime::UNIX_EPOCH;

/// Answers what it is told, and denies the rest.
#[derive(Default)]
struct Service {
    /// By the id of an object and the name of a permission.
    decisions: HashMap<(String, &'static str), Decision>,
    failure: Option<RelationshipError>,
    /// How long a call takes.
    delay: Duration,
    calls: Mutex<Vec<Vec<String>>>,
    running: AtomicUsize,
    most_running: AtomicUsize,
}

impl Service {
    fn failing() -> Self {
        Self {
            failure: Some(RelationshipError::Unavailable("down".into())),
            ..Self::default()
        }
    }

    fn with(mut self, object: &str, permission: &'static str, decision: Decision) -> Self {
        let key = (object.to_owned(), permission);
        self.decisions.insert(key, decision);
        self
    }

    /// The checks of each call since the last time, as "object permission", in order.
    fn calls(&self) -> Vec<Vec<String>> {
        let mut calls = std::mem::take(&mut *self.calls.lock().unwrap());
        calls.iter_mut().for_each(|checks| checks.sort());
        calls
    }

    fn decide(&self, check: &Check) -> Decision {
        let key = (check.object.id.clone(), check.permission_name());
        let decision = self.decisions.get(&key).copied();
        decision.unwrap_or(Decision::Denied)
    }
}

#[async_trait]
impl Relationships for Service {
    async fn write(&self, _: &RelationshipBatch) -> RelationshipResult<()> {
        unreachable!("deciding changes nothing")
    }

    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>> {
        assert_eq!(user.as_str(), "ana");
        let names = checks
            .iter()
            .map(|check| format!("{} {}", check.object.id, check.permission_name()));
        self.calls.lock().unwrap().push(names.collect());
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_running.fetch_max(running, Ordering::SeqCst);
        sleep(self.delay).await;
        self.running.fetch_sub(1, Ordering::SeqCst);
        match &self.failure {
            Some(error) => Err(error.clone()),
            None => Ok(checks.iter().map(|check| self.decide(check)).collect()),
        }
    }

    async fn of_object(&self, _: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        unreachable!("deciding reads no relationships")
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        unreachable!("deciding does not read the model")
    }

    async fn write_model(&self, _: &RelationshipModel) -> RelationshipResult<()> {
        unreachable!("deciding changes nothing")
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        unreachable!("deciding does not look at the client")
    }
}

/// An evaluator without any memberships or grants, for "ana" of "acme".
struct Setup {
    access: AccessControl,
    service: Arc<Service>,
    memberships: Arc<MemoryMemberships>,
    folders: Arc<MemoryFolders>,
    links: Arc<MemoryShareLinks>,
    clock: Arc<FixedClock>,
    changes: Arc<MemoryAccessChanges>,
    teamspaces: Arc<MemoryTeamspaces>,
}

fn ana() -> CallerContext {
    CallerContext::new("ana", "acme")
}

/// `folder` and `teamspace` are empty for none.
fn document(id: &str, teamspace: &str, folder: &str, owner: &str) -> Document {
    let some = |id: &str| (!id.is_empty()).then(|| id.to_owned());
    let new = NewDocument {
        id: id.into(),
        workspace_id: "ws".into(),
        tenant_id: "acme".into(),
        title: "Document".into(),
        parent_id: None,
        position: 0,
        created_by: "bo".into(),
        created_at: AT,
        teamspace_id: some(teamspace).map(Into::into),
        collection_id: None,
    };
    Document {
        folder_id: some(folder).map(Into::into),
        owner_id: owner.into(),
        ..Document::create(new).unwrap()
    }
}

fn folder(id: &str, parent: &str, owner: &str) -> Folder {
    Folder {
        id: id.into(),
        workspace_id: "ws".into(),
        tenant_id: "acme".into(),
        name: "Folder".into(),
        created_by: "bo".into(),
        created_at: AT,
        teamspace_id: None,
        parent_folder_id: (!parent.is_empty()).then(|| parent.into()),
        owner_id: owner.into(),
    }
}

fn teamspace() -> Teamspace {
    Teamspace {
        id: "t".into(),
        workspace_id: "ws".into(),
        tenant_id: "acme".into(),
        name: "Team".into(),
        icon: "T".into(),
        created_by: "bo".into(),
        created_at: AT,
    }
}

/// So many private documents of the caller, each with a check of its own.
fn own_documents(count: usize) -> Vec<Document> {
    let documents = (0..count).map(|number| document(&format!("d{number}"), "", "", "ana"));
    documents.collect()
}

fn ids(documents: &[Document]) -> Vec<&str> {
    documents.iter().map(|it| it.id.as_str()).collect()
}

impl Setup {
    fn new(service: Service) -> Self {
        let service = Arc::new(service);
        let memberships = Arc::new(MemoryMemberships::default());
        let folders = Arc::new(MemoryFolders::default());
        let links = Arc::new(MemoryShareLinks::default());
        let clock = Arc::new(FixedClock::default());
        let teamspaces = Arc::new(MemoryTeamspaces::default());
        let changes = Arc::new(MemoryAccessChanges::of(
            Arc::new(MemoryWorkspaces::default()),
            teamspaces.clone(),
            folders.clone(),
            Arc::new(MemoryDocuments::default()),
        ));
        let local = AccessControl::new(
            memberships.clone(),
            teamspaces.clone(),
            links.clone(),
            folders.clone(),
            clock.clone(),
        );
        Self {
            access: local.decided_by(service.clone(), changes.clone()),
            service,
            memberships,
            folders,
            links,
            clock,
            changes,
            teamspaces,
        }
    }

    /// The same with decisions remembered, once `AccessNews::follow` runs.
    fn remembering(self) -> (Self, Arc<AccessNews>) {
        let news = AccessNews::new("here".into(), Arc::<MemoryBus>::default());
        let news = Arc::new(news);
        let sync = AccessSync {
            changes: self.changes.clone(),
            rows: AccessRows {
                memberships: self.memberships.clone(),
                teamspaces: self.teamspaces.clone(),
                folders: self.folders.clone(),
                documents: Arc::<MemoryDocuments>::default(),
            },
            relationships: self.service.clone(),
            clock: self.clock.clone(),
            ids: Arc::<SequentialIds>::default(),
            state: SyncState::default(),
        };
        let delivery = AccessDelivery {
            sync: Arc::new(sync),
            news: news.clone(),
        };
        let access = self.access.clone().delivered_by(delivery);
        (Self { access, ..self }, news)
    }

    /// Queues a change as storage does.
    fn change(&self, kind: ObjectType, id: &str) {
        self.changes.queue(ObjectRef::new(kind, id), AT);
    }

    async fn grant(&self, document: &str) {
        let grant = DocumentGrant {
            document_id: document.into(),
            user_id: "ana".into(),
            role: Role::Viewer,
            granted_at: AT,
        };
        self.memberships.add_document_grant(&grant).await.unwrap();
    }

    /// A link that the caller has opened. It expires after 60 seconds.
    async fn link(&self, document: &Document, permission: SharePermission) {
        let link = ShareLink {
            id: "link".into(),
            document_id: document.id.clone(),
            permission,
            created_by: "bo".into(),
            created_at: AT,
            expires_at: Some(self.clock.now() + chrono::Duration::seconds(60)),
            revoked_at: None,
        };
        self.links.add(&link).await.unwrap();
        let opening = ShareLinkOpening {
            link,
            user_id: "ana".into(),
            opened_at: AT,
        };
        self.links.add_opening(&opening).await.unwrap();
    }
}

#[tokio::test]
async fn one_document_takes_one_call_with_the_five_permissions() {
    let service = Service::default()
        .with("d", "read", Decision::Allowed)
        .with("d", "comment", Decision::Allowed);
    let setup = Setup::new(service);
    let document = document("d", "t", "f", "bo");
    let role = setup.access.document_role(&ana(), &document).await;
    assert_eq!(role.unwrap(), Some(Role::Commenter));
    let asked = ["d annotate", "d comment", "d manage", "d read", "d write"];
    assert_eq!(setup.service.calls(), [asked]);

    let ana = ana();
    let access = &setup.access;
    let refused = access.require_document(&ana, &document, Role::Annotator);
    assert_fails!(refused.await, NotAuthorized);
}

/// Of the teamspace the permission itself is asked, and of the folders the one that they
/// pass on.
#[tokio::test]
async fn a_list_asks_about_containers_and_not_about_what_they_open() {
    let setup = Setup::new(Service::default().with("t", "read", Decision::Allowed));
    let documents: Vec<_> = (0..200)
        .map(|number| {
            document(
                &format!("d{number}"),
                "t",
                &format!("f{}", number % 10),
                "bo",
            )
        })
        .collect();
    let visible = setup.access.visible(&ana(), documents.clone()).await;
    assert_eq!(visible.unwrap(), documents);
    let mut asked: Vec<_> = (0..10).map(|id| format!("f{id} read_inside")).collect();
    asked.push("t read".into());
    assert_eq!(setup.service.calls(), [asked]);
}

#[tokio::test]
async fn of_the_rest_only_own_and_granted_documents_are_asked_about() {
    let service = Service::default()
        .with("open", "read_inside", Decision::Allowed)
        .with("own", "read", Decision::Allowed)
        .with("granted", "read", Decision::Allowed);
    let setup = Setup::new(service);
    setup.grant("granted").await;
    setup.grant("too-late").await;
    let documents = vec![
        document("own", "", "", "ana"),
        document("foreign", "", "", "bo"),
        document("filed", "", "open", "bo"),
        document("closed", "t", "shut", "bo"),
        // Not private any more, so having owned it gives nothing.
        document("left", "t", "", "ana"),
        document("granted", "t", "shut", "bo"),
        // Granted by the rows, but not (yet) in the graph, which decides.
        document("too-late", "", "", "bo"),
    ];
    let visible = setup.access.visible(&ana(), documents).await.unwrap();
    assert_eq!(ids(&visible), ["own", "filed", "granted"]);
    let calls = setup.service.calls();
    assert_eq!(calls[0], ["open read_inside", "shut read_inside", "t read"]);
    assert_eq!(calls[1..], [["granted read", "own read", "too-late read"]]);
}

#[tokio::test]
async fn folders_are_asked_the_same_way_for_their_roles() {
    let service = Service::default()
        .with("top", "read_inside", Decision::Allowed)
        .with("granted", "read", Decision::Allowed)
        .with("granted", "comment", Decision::Allowed);
    let setup = Setup::new(service);
    let grant = FolderGrant {
        folder_id: "granted".into(),
        user_id: "ana".into(),
        role: Role::Commenter,
        granted_by: "bo".into(),
        granted_at: AT,
    };
    setup.folders.add_grant(&grant).await.unwrap();
    let folders = vec![
        folder("inner", "top", "bo"),
        folder("granted", "top", "bo"),
        folder("foreign", "", "bo"),
    ];
    let visible = setup.access.visible_folders(&ana(), folders).await.unwrap();
    let visible: Vec<_> = visible
        .iter()
        .map(|(folder, role)| (folder.id.as_str(), *role))
        .collect();
    assert_eq!(
        visible,
        [("inner", Role::Viewer), ("granted", Role::Commenter)]
    );
    let calls = setup.service.calls();
    // What the folder above gives needs no question.
    let asked = ["annotate", "comment", "manage", "write"].map(|it| format!("granted {it}"));
    assert_eq!((calls.len(), &calls[1][..]), (2, &asked[..]));
}

#[tokio::test(start_paused = true)]
async fn a_long_list_is_split_into_calls_of_25_with_4_at_once() {
    let service = Service {
        delay: Duration::from_millis(100),
        ..Service::default()
    };
    let setup = Setup::new(service);
    let start = Instant::now();
    let visible = setup.access.visible(&ana(), own_documents(260)).await;
    assert_eq!(visible.unwrap(), []);
    let mut sizes: Vec<_> = setup.service.calls().iter().map(Vec::len).collect();
    sizes.sort_unstable();
    assert_eq!((sizes[0], &sizes[1..]), (10, &[25; 10][..]));
    assert_eq!(setup.service.most_running.load(Ordering::SeqCst), 4);
    assert_eq!(start.elapsed().as_millis(), 300);
}

/// Spec requirement "Unknown answers never decide access".
#[tokio::test]
async fn without_an_answer_nothing_is_allowed_or_denied() {
    let failures = [
        RelationshipError::Unavailable("down".into()),
        RelationshipError::NotPermitted("no rebac:check".into()),
        RelationshipError::NoModel,
        RelationshipError::Unsupported,
        RelationshipError::Rejected("wrong".into()),
    ];
    for failure in failures {
        let setup = Setup::new(Service {
            failure: Some(failure),
            ..Service::default()
        });
        let (access, ana) = (&setup.access, ana());
        let (one, two) = (document("d", "t", "f", "ana"), document("e", "", "", "ana"));
        assert_fails!(access.document_role(&ana, &one).await, UpstreamUnavailable);
        let opened = access.require_document(&ana, &one, Role::Viewer).await;
        assert_fails!(opened, UpstreamUnavailable);
        let listed = access.visible(&ana, vec![one, two]).await;
        assert_fails!(listed, UpstreamUnavailable);
        let folders = vec![folder("f", "", "ana"), folder("g", "f", "bo")];
        assert_fails!(
            access.folder_role(&ana, &folders[0]).await,
            UpstreamUnavailable
        );
        assert_fails!(
            access.visible_folders(&ana, folders).await,
            UpstreamUnavailable
        );
        let (workspace, required) = ("ws".into(), Role::Viewer);
        let role = access.workspace_role(&ana, &workspace).await;
        assert_fails!(role, UpstreamUnavailable);
        let entered = access.require_workspace(&ana, &workspace, required).await;
        assert_fails!(entered, UpstreamUnavailable);
        let teamspace = teamspace();
        let entered = access.require_teamspace(&ana, &teamspace, required).await;
        assert_fails!(entered, UpstreamUnavailable);
    }
}

/// Spec scenario "One item of a list has no answer".
#[tokio::test]
async fn one_open_answer_leaves_no_shorter_list() {
    let service = || Service::default().with("d0", "read", Decision::Allowed);
    let setup = Setup::new(service().with("d1", "read", Decision::NoAnswer));
    let listed = setup.access.visible(&ana(), own_documents(3)).await;
    assert_fails!(listed, UpstreamUnavailable);

    // The same for a container, unless the item is open in another way.
    let setup = Setup::new(service().with("f", "read_inside", Decision::NoAnswer));
    let own = document("d0", "", "f", "ana");
    let listed = setup
        .access
        .visible(&ana(), vec![own.clone(), own.clone()])
        .await;
    assert_eq!(listed.unwrap().len(), 2);
    let foreign = document("d2", "", "f", "bo");
    let listed = setup.access.visible(&ana(), vec![own, foreign]).await;
    assert_fails!(listed, UpstreamUnavailable);
}

#[tokio::test]
async fn what_is_known_of_a_document_still_counts() {
    let service = Service::default()
        .with("d", "read", Decision::Allowed)
        .with("d", "write", Decision::NoAnswer);
    let setup = Setup::new(service);
    let (access, ana, document) = (&setup.access, ana(), document("d", "", "", "bo"));
    let role = access.require_document(&ana, &document, Role::Viewer).await;
    assert_eq!(role.unwrap(), Role::Viewer);
    let edited = access.require_document(&ana, &document, Role::Editor);
    assert_fails!(edited.await, UpstreamUnavailable);
    let owned = access.require_document(&ana, &document, Role::Owner).await;
    assert_fails!(owned, NotAuthorized);
    assert_fails!(
        access.document_role(&ana, &document).await,
        UpstreamUnavailable
    );
}

/// Design D-7: access that a link gives is known without the service.
#[tokio::test]
async fn a_link_that_suffices_works_without_an_answer() {
    let setup = Setup::new(Service::failing());
    let (access, ana, document) = (&setup.access, ana(), document("d", "", "", "bo"));
    setup.link(&document, SharePermission::Comment).await;
    let role = access.require_document(&ana, &document, Role::Viewer).await;
    assert_eq!(role.unwrap(), Role::Commenter);
    let listed = access.visible(&ana, vec![document.clone()]).await;
    assert_eq!(listed.unwrap().len(), 1);
    // They may have more in another way.
    let edited = access.require_document(&ana, &document, Role::Editor);
    assert_fails!(edited.await, UpstreamUnavailable);
    let known = access.require_known_role(&ana, &document, Role::Viewer);
    assert_fails!(known.await, UpstreamUnavailable);

    setup.clock.tick(60);
    let role = access.require_document(&ana, &document, Role::Viewer);
    assert_fails!(role.await, UpstreamUnavailable);
}

/// Spec scenario "A user of another organization": whatever the graph would say.
#[tokio::test]
async fn people_of_another_organization_are_not_asked_about() {
    let service = Service::default()
        .with("d", "manage", Decision::Allowed)
        .with("f", "manage", Decision::Allowed);
    let setup = Setup::new(service);
    let access = &setup.access;
    let elsewhere = CallerContext::new("ana", "globex");
    let (document, folder) = (document("d", "", "f", "ana"), folder("f", "", "ana"));
    setup.link(&document, SharePermission::Edit).await;
    let role = access.document_role(&elsewhere, &document).await;
    assert_eq!(role.unwrap(), None);
    let role = access.folder_role(&elsewhere, &folder).await;
    assert_eq!(role.unwrap(), None);
    assert_eq!(setup.service.calls(), Vec::<Vec<String>>::new());

    let own = Document {
        tenant_id: "globex".into(),
        ..own_documents(1).remove(0)
    };
    let mixed = [document.clone(), own, document];
    let roles = access.document_roles(&elsewhere, &mixed).await;
    assert_eq!(roles.unwrap(), [None; 3]);
    let asked = setup.service.calls().concat();
    assert_eq!(asked.len(), Permission::ALL.len());
    assert!(asked.iter().all(|check| check.starts_with("d0 ")));
}

#[tokio::test(start_paused = true)]
async fn all_calls_together_take_3_seconds_at_most() {
    let service = Service {
        delay: Duration::from_millis(900),
        ..Service::default()
    };
    let setup = Setup::new(service);
    let start = Instant::now();
    let listed = setup.access.visible(&ana(), own_documents(500)).await;
    assert_fails!(listed, UpstreamUnavailable);
    assert_eq!(start.elapsed().as_secs(), 3);
}

#[tokio::test]
async fn after_a_failed_call_no_other_is_made() {
    let setup = Setup::new(Service::failing());
    let mut documents = own_documents(500);
    documents.push(document("e", "t", "f", "bo"));
    let listed = setup.access.visible(&ana(), documents).await;
    assert_fails!(listed, UpstreamUnavailable);
    assert_eq!(setup.service.calls().len(), 1);
}

/// Spec scenario "Removal while deliveries are held up", with the graph as before and with
/// no answer from it.
#[tokio::test]
async fn removed_access_ends_while_the_change_is_queued() {
    let stale = || Service::default().with("d", "manage", Decision::Allowed);
    for service in [stale(), Service::failing()] {
        let setup = Setup::new(service);
        let (access, ana, document) = (&setup.access, ana(), document("d", "", "", "bo"));
        setup.change(ObjectType::Document, "d");
        assert_eq!(access.document_role(&ana, &document).await.unwrap(), None);
        let opened = access.require_document(&ana, &document, Role::Viewer);
        assert_fails!(opened.await, NotAuthorized);
        let listed = access.visible(&ana, vec![document.clone()]).await;
        assert_eq!(listed.unwrap(), []);
        // Lowered and not ended.
        setup.grant("d").await;
        let edited = access.require_document(&ana, &document, Role::Editor);
        assert_fails!(edited.await, NotAuthorized);
    }
}

#[tokio::test]
async fn given_access_waits_for_the_graph() {
    let setup = Setup::new(Service::default());
    let (access, ana, document) = (&setup.access, ana(), document("d", "", "", "bo"));
    setup.grant("d").await;
    setup.change(ObjectType::Document, "d");
    assert_eq!(access.document_role(&ana, &document).await.unwrap(), None);

    let setup = Setup::new(Service::failing());
    setup.grant("d").await;
    setup.change(ObjectType::Document, "d");
    let role = setup.access.document_role(&ana, &document).await;
    assert_fails!(role, UpstreamUnavailable);
}

/// The graph still allows everything here, and the rows nothing.
#[tokio::test]
async fn a_change_counts_for_all_that_is_below_it() {
    let service = || {
        let ids = ["d", "f", "t", "ws"];
        let all = ids.into_iter().fold(Service::default(), |service, id| {
            service.with(id, "manage", Decision::Allowed)
        });
        let all = all.with("f", "manage_inside", Decision::Allowed);
        all.with("f", "read_inside", Decision::Allowed)
    };
    let inner = Folder {
        teamspace_id: Some("t".into()),
        ..folder("f", "top", "bo")
    };
    let roles = async |kind: ObjectType, id: &str| {
        let setup = Setup::new(service());
        setup.teamspaces.add(&teamspace()).await.unwrap();
        for folder in [&folder("top", "", "bo"), &inner] {
            setup.folders.add(folder).await.unwrap();
        }
        setup.change(kind, id);
        let (access, ana) = (&setup.access, ana());
        let document = document("d", "t", "f", "bo");
        let required = Role::Viewer;
        [
            access
                .require_document(&ana, &document, required)
                .await
                .is_ok(),
            access.folder_role(&ana, &inner).await.unwrap().is_some(),
            access
                .require_teamspace(&ana, &teamspace(), required)
                .await
                .is_ok(),
            access
                .require_workspace(&ana, &"ws".into(), required)
                .await
                .is_ok(),
        ]
    };
    let cases = [
        (ObjectType::Workspace, "ws", [false; 4]),
        (ObjectType::Teamspace, "t", [false, false, false, true]),
        (ObjectType::Folder, "top", [false, false, true, true]),
        (ObjectType::Folder, "f", [false, false, true, true]),
        (ObjectType::Document, "d", [false, true, true, true]),
        (ObjectType::Document, "e", [true; 4]),
    ];
    for (kind, id, expected) in cases {
        assert_eq!(roles(kind, id).await, expected, "{kind:?} {id}");
    }
}

/// Only the changed items of a list are decided by the rows too.
#[tokio::test]
async fn a_change_leaves_the_rest_of_a_list_to_the_graph() {
    let service = Service::default()
        .with("d0", "read", Decision::Allowed)
        .with("d1", "read", Decision::Allowed)
        .with("d2", "read", Decision::Allowed);
    let setup = Setup::new(service);
    let mut documents = own_documents(3);
    // The rows say that it was given away, and the graph does not know yet.
    documents[1].owner_id = "bo".into();
    setup.grant("d1").await;
    setup.change(ObjectType::Document, "d1");
    setup.change(ObjectType::Document, "d2");
    let visible = setup.access.visible(&ana(), documents.clone()).await;
    assert_eq!(ids(&visible.unwrap()), ["d0", "d1", "d2"]);
    setup
        .memberships
        .remove_document_grant(&"d1".into(), &"ana".into())
        .await
        .unwrap();
    let visible = setup.access.visible(&ana(), documents).await;
    assert_eq!(ids(&visible.unwrap()), ["d0", "d2"]);
}

/// A repeated delivery of what the graph has already is no change.
#[tokio::test]
async fn an_object_that_is_only_looked_at_again_does_not_count() {
    let setup = Setup::new(Service::default().with("ws", "read", Decision::Allowed));
    let workspace = ObjectRef::new(ObjectType::Workspace, "ws");
    let again = [workspace.clone()];
    setup.changes.queue_again(&again).await.unwrap();
    let role = setup.access.workspace_role(&ana(), &"ws".into()).await;
    assert_eq!(role.unwrap(), Some(Role::Viewer));
    setup.change(ObjectType::Workspace, "ws");
    let role = setup.access.workspace_role(&ana(), &"ws".into()).await;
    assert_eq!(role.unwrap(), None);
    let member = WorkspaceMembership {
        workspace_id: "ws".into(),
        user_id: "ana".into(),
        role: Role::Owner,
        granted_at: AT,
    };
    setup
        .memberships
        .add_workspace_member(&member)
        .await
        .unwrap();
    let role = setup.access.workspace_role(&ana(), &"ws".into()).await;
    assert_eq!(role.unwrap(), Some(Role::Viewer));
}

/// A link is known without the graph and is not lowered.
#[tokio::test]
async fn a_change_takes_nothing_from_a_link() {
    let setup = Setup::new(Service::failing());
    let document = document("d", "", "", "bo");
    setup.link(&document, SharePermission::Comment).await;
    setup.change(ObjectType::Document, "d");
    let role = setup.access.document_role(&ana(), &document).await;
    assert_eq!(role.unwrap(), Some(Role::Commenter));
}

const SECOND: Duration = Duration::from_secs(1);

async fn followed(service: Service) -> (Setup, Arc<AccessNews>) {
    let (setup, news) = Setup::new(service).remembering();
    let following = news.clone();
    tokio::spawn(async move { following.follow().await });
    sleep(Duration::from_millis(1)).await;
    (setup, news)
}

#[tokio::test(start_paused = true)]
async fn a_decision_is_asked_for_once_in_5_seconds() {
    let service = Service::default().with("d", "read", Decision::Allowed);
    let (setup, news) = followed(service).await;
    let (access, ana, document) = (&setup.access, ana(), document("d", "", "", "bo"));
    let role = async || access.document_role(&ana, &document).await.unwrap();
    for _ in 0..3 {
        assert_eq!(role().await, Some(Role::Viewer));
        // Denials are remembered as well, for whoever asks.
        let edited = access.require_document(&ana, &document, Role::Editor);
        assert_fails!(edited.await, NotAuthorized);
        assert_eq!(
            access
                .visible(&ana, vec![document.clone()])
                .await
                .unwrap()
                .len(),
            1
        );
    }
    assert_eq!(setup.service.calls().len(), 1);

    // Live connections, sharing and moving always ask.
    let current = access.current().document_role(&ana, &document).await;
    assert_eq!(current.unwrap(), Some(Role::Viewer));
    assert_eq!(setup.service.calls().len(), 1);

    news.publish(&["other".into()]).await;
    role().await;
    assert_eq!(setup.service.calls().len(), 0);
    news.publish(from_ref(&document.workspace_id)).await;
    role().await;
    role().await;
    assert_eq!(setup.service.calls().len(), 2);
    sleep(SECOND * 3).await;
    role().await;
    sleep(SECOND * 4).await;
    role().await;
    assert_eq!(setup.service.calls().len(), 1);
    sleep(SECOND).await;
    role().await;
    assert_eq!(setup.service.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_list_asks_only_for_what_is_not_remembered() {
    let service = Service::default().with("f", "read_inside", Decision::Allowed);
    let (setup, _news) = followed(service).await;
    let list = |ids: [&str; 2]| ids.map(|id| document(id, "", "f", "bo")).to_vec();
    for ids in [["a", "b"], ["c", "d"]] {
        let visible = setup.access.visible(&ana(), list(ids)).await.unwrap();
        assert_eq!(visible.len(), 2);
    }
    assert_eq!(setup.service.calls(), [["f read_inside"]]);
}

/// Neither used nor made: what the graph says now may be from before the change.
#[tokio::test(start_paused = true)]
async fn no_decision_is_remembered_while_a_change_is_queued() {
    let service = Service::default().with("d", "read", Decision::Allowed);
    let (setup, _news) = followed(service).await;
    let (ana, one, other) = (
        ana(),
        document("d", "", "", "bo"),
        document("e", "", "", "ana"),
    );
    let role = async || setup.access.document_role(&ana, &one).await.unwrap();
    assert_eq!(role().await, Some(Role::Viewer));
    setup.change(ObjectType::Document, "d");
    assert_eq!(role().await, None);
    assert_eq!(setup.service.calls().len(), 2);
    let list = vec![one.clone(), other];
    assert_eq!(setup.access.visible(&ana, list).await.unwrap(), []);
    assert_eq!(setup.service.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_missing_answer_is_not_remembered() {
    let open = Service::default().with("d", "manage", Decision::NoAnswer);
    for (service, calls) in [(open, 2), (Service::failing(), 2)] {
        let (setup, _news) = followed(service).await;
        let document = document("d", "", "", "bo");
        for _ in 0..2 {
            let role = setup.access.document_role(&ana(), &document).await;
            assert_fails!(role, UpstreamUnavailable);
        }
        let asked = setup.service.calls();
        assert_eq!(asked.len(), calls);
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_from_before_a_change_is_not_remembered() {
    let slow = Service {
        delay: SECOND,
        ..Service::default()
    };
    let (setup, news) = followed(slow).await;
    let document = document("d", "", "", "bo");
    let (access, asked) = (setup.access.clone(), document.clone());
    let under_way = tokio::spawn(async move { access.document_role(&ana(), &asked).await });
    sleep(SECOND / 2).await;
    news.publish(from_ref(&document.workspace_id)).await;
    under_way.await.unwrap().unwrap();
    sleep(SECOND * 3).await;
    let role = setup.access.document_role(&ana(), &document).await;
    role.unwrap();
    assert_eq!(setup.service.calls().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn without_news_from_others_nothing_is_remembered() {
    let (setup, _news) = Setup::new(Service::default()).remembering();
    let document = document("d", "", "", "bo");
    for _ in 0..2 {
        let role = setup.access.document_role(&ana(), &document).await;
        assert_eq!(role.unwrap(), None);
    }
    assert_eq!(setup.service.calls().len(), 2);
}
