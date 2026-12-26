//! One behaviour for the in-memory relationships and those in Pyloros
//! (relationship-permissions spec).
//!
//! The adapter runs against a local server that speaks Pyloros's interface. It also runs
//! against a real Pyloros when `PYLOROS_TEST_URL` is set, see
//! `docs/integration-testing.md`.

use crate::fake_pyloros;
use crate::random_rows::RandomRows;
use crate::support::http;
use cyberarche_application::memory::MemoryRelationships;
use cyberarche_application::ports::relationships::{
    Check, Decision, MAX_ITEMS, Operation, RelationshipBatch, RelationshipError, Relationships,
};
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission, Relationship};
use cyberarche_providers::{
    AuthConfig, ClientCredentials, PylorosRelationships, RelationshipLimits,
};
use std::slice::from_ref;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const ROLES: [Role; 5] = [
    Role::Viewer,
    Role::Commenter,
    Role::Annotator,
    Role::Editor,
    Role::Owner,
];

struct Graph {
    relationships: Arc<dyn Relationships>,
    /// Two users with an account.
    users: [UserId; 2],
}

fn new_user() -> UserId {
    Uuid::new_v4().to_string().into()
}

/// An object that no other test uses.
fn new(kind: ObjectType) -> ObjectRef {
    ObjectRef::new(kind, Uuid::new_v4().simple().to_string())
}

fn check(object: &ObjectRef, permission: Permission) -> Check {
    Check::on(object.clone(), permission)
}

impl Graph {
    fn memory() -> Self {
        let users = [new_user(), new_user()];
        let relationships = Arc::new(MemoryRelationships::with_accounts(users.clone()));
        Self {
            relationships,
            users,
        }
    }

    async fn local_server() -> Self {
        let users = [new_user(), new_user()];
        let base_url = fake_pyloros::start(&users).await;
        Self::over_http(&base_url, "client", "secret", users)
    }

    fn pyloros() -> Option<Self> {
        let Ok(url) = std::env::var("PYLOROS_TEST_URL") else {
            eprintln!("skipped: PYLOROS_TEST_URL is not set");
            return None;
        };
        let needed = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} not set"));
        let users: Vec<UserId> = needed("PYLOROS_TEST_USERS")
            .split(',')
            .map(|user| user.trim().into())
            .collect();
        let users = users.try_into().expect("two ids in PYLOROS_TEST_USERS");
        let id = needed("PYLOROS_TEST_CLIENT_ID");
        let secret = needed("PYLOROS_TEST_CLIENT_SECRET");
        Some(Self::over_http(&url, &id, &secret, users))
    }

    fn over_http(url: &str, id: &str, secret: &str, users: [UserId; 2]) -> Self {
        let config = AuthConfig {
            base_url: url.to_owned(),
            client_id: id.to_owned(),
            client_secret: secret.to_owned(),
            ..AuthConfig::default()
        };
        let limits = RelationshipLimits {
            check_timeout: Duration::from_secs(10),
            ..RelationshipLimits::default()
        };
        let credentials = Arc::new(ClientCredentials::new(&config, http()).unwrap());
        let relationships = PylorosRelationships::new(&config, http(), credentials, limits);
        Self {
            relationships: Arc::new(relationships.unwrap()),
            users,
        }
    }

    async fn try_change(
        &self,
        writes: &[Relationship],
        deletes: &[Relationship],
    ) -> Result<(), RelationshipError> {
        let batch = RelationshipBatch {
            writes: writes.to_vec(),
            deletes: deletes.to_vec(),
        };
        self.relationships.write(&batch).await
    }

    async fn write(&self, relationships: &[Relationship]) {
        self.try_change(relationships, &[]).await.unwrap();
    }

    async fn delete(&self, relationships: &[Relationship]) {
        self.try_change(&[], relationships).await.unwrap();
    }

    async fn assert(
        &self,
        user: &UserId,
        object: &ObjectRef,
        permission: Permission,
        expected: Decision,
    ) {
        let check = check(object, permission);
        let decision = self.relationships.check(user, &check).await;
        assert_eq!(decision, Ok(expected), "{permission:?} on {object:?}");
    }
}

async fn the_model_reads_back_as_installed(graph: &Graph) {
    for _ in 0..2 {
        graph
            .relationships
            .write_model(access_model())
            .await
            .unwrap();
        let installed = graph.relationships.read_model().await.unwrap();
        assert_eq!(installed.as_ref(), Some(access_model()));
    }
    let missing = graph.relationships.missing_scopes().await;
    assert_eq!(missing.unwrap(), [""; 0]);
}

/// Every role on every type, as `Permission::role` says.
async fn a_role_has_its_permissions_and_those_of_weaker_ones(graph: &Graph) {
    let [ana, bo] = &graph.users;
    let kinds = ObjectType::ALL.into_iter();
    let held: Vec<_> = kinds
        .flat_map(|kind| ROLES.map(|role| (new(kind), role)))
        .collect();
    let written: Vec<_> = held
        .iter()
        .map(|(object, role)| Relationship::role(object.clone(), *role, ana))
        .collect();
    graph.write(&written).await;
    let asked: Vec<_> = held
        .iter()
        .flat_map(|(object, role)| Permission::ALL.map(|asked| (object, *role, asked)))
        .collect();
    let checks: Vec<_> = asked
        .iter()
        .map(|(object, _, permission)| check(object, *permission))
        .collect();
    assert_eq!(checks.len(), MAX_ITEMS);
    let decisions = graph.relationships.check_bulk(ana, &checks).await.unwrap();
    assert_eq!(decisions.len(), checks.len());
    for ((object, role, permission), decision) in asked.into_iter().zip(decisions) {
        let expected = match role >= permission.role() {
            true => Decision::Allowed,
            false => Decision::Denied,
        };
        assert_eq!(decision, expected, "{role:?} {permission:?} {object:?}");
    }
    let others = graph.relationships.check_bulk(bo, &checks).await.unwrap();
    assert!(others.iter().all(|decision| *decision == Decision::Denied));
    let nobody = graph.relationships.check_bulk(&new_user(), &checks).await;
    assert!(
        nobody
            .unwrap()
            .iter()
            .all(|decision| *decision == Decision::Denied)
    );
    graph.delete(&written).await;
}

/// The longest path there is: 10 folders.
async fn a_role_on_a_folder_reaches_everything_inside(graph: &Graph) {
    let [ana, _] = &graph.users;
    let mut path: Vec<_> = (0..10).map(|_| new(ObjectType::Folder)).collect();
    path.push(new(ObjectType::Document));
    let parents = path
        .windows(2)
        .map(|pair| Relationship::parent(pair[1].clone(), pair[0].clone()));
    let mut written: Vec<_> = parents.collect();
    let document = path.last().unwrap();
    let role = Relationship::role(path[0].clone(), Role::Annotator, ana);
    graph.write(&written).await;
    graph.write(from_ref(&role)).await;
    graph
        .assert(ana, document, Permission::Annotate, Decision::Allowed)
        .await;
    graph
        .assert(ana, document, Permission::Write, Decision::Denied)
        .await;
    graph.delete(&[role]).await;
    graph
        .assert(ana, document, Permission::Read, Decision::Denied)
        .await;

    // A role further down does not reach up.
    let below = Relationship::role(path[1].clone(), Role::Owner, ana);
    graph.write(from_ref(&below)).await;
    graph
        .assert(ana, document, Permission::Manage, Decision::Allowed)
        .await;
    graph
        .assert(ana, &path[0], Permission::Read, Decision::Denied)
        .await;
    written.push(below);
    graph.delete(&written).await;
}

/// Roles on a workspace and a teamspace count for what is in the teamspace itself, not for
/// what is only in a folder there.
async fn a_role_on_a_teamspace_does_not_pass_through_folders(graph: &Graph) {
    let [ana, bo] = &graph.users;
    let (workspace, teamspace) = (new(ObjectType::Workspace), new(ObjectType::Teamspace));
    let (outer, inner) = (new(ObjectType::Folder), new(ObjectType::Folder));
    let document = new(ObjectType::Document);
    let written = [
        Relationship::parent(teamspace.clone(), workspace.clone()),
        Relationship::parent(outer.clone(), teamspace.clone()),
        Relationship::parent(inner.clone(), outer.clone()),
        Relationship::parent(document.clone(), inner.clone()),
        Relationship::role(workspace, Role::Annotator, ana),
        Relationship::role(teamspace.clone(), Role::Editor, bo),
    ];
    graph.write(&written).await;
    for (user, allowed, denied) in [
        (ana, Permission::Annotate, Permission::Write),
        (bo, Permission::Write, Permission::Manage),
    ] {
        graph.assert(user, &outer, allowed, Decision::Allowed).await;
        graph.assert(user, &outer, denied, Decision::Denied).await;
        for object in [&inner, &document] {
            graph
                .assert(user, object, Permission::Read, Decision::Denied)
                .await;
        }
    }
    let there = Relationship::parent(document.clone(), teamspace);
    graph.write(from_ref(&there)).await;
    graph
        .assert(ana, &document, Permission::Annotate, Decision::Allowed)
        .await;
    graph
        .assert(bo, &document, Permission::Write, Decision::Allowed)
        .await;
    graph.delete(&[there]).await;
    graph.delete(&written).await;
}

async fn an_object_in_two_others_gets_the_roles_of_both(graph: &Graph) {
    let [ana, _] = &graph.users;
    let (folder, teamspace) = (new(ObjectType::Folder), new(ObjectType::Teamspace));
    let document = new(ObjectType::Document);
    let written = [
        Relationship::parent(document.clone(), folder.clone()),
        Relationship::parent(document.clone(), teamspace.clone()),
        Relationship::role(folder, Role::Viewer, ana),
        Relationship::role(teamspace, Role::Editor, ana),
    ];
    graph.write(&written).await;
    graph
        .assert(ana, &document, Permission::Write, Decision::Allowed)
        .await;
    graph.delete(&written[1..2]).await;
    graph
        .assert(ana, &document, Permission::Write, Decision::Denied)
        .await;
    graph
        .assert(ana, &document, Permission::Read, Decision::Allowed)
        .await;
    graph.delete(&written).await;
}

async fn beyond_16_steps_there_is_no_answer(graph: &Graph) {
    let [ana, _] = &graph.users;
    let folders: Vec<_> = (0..18).map(|_| new(ObjectType::Folder)).collect();
    let parents = folders
        .windows(2)
        .map(|pair| Relationship::parent(pair[1].clone(), pair[0].clone()));
    let mut written: Vec<_> = parents.collect();
    written.push(Relationship::role(folders[0].clone(), Role::Viewer, ana));
    graph.write(&written).await;
    let checks = [0, 16, 17].map(|depth| check(&folders[depth], Permission::Read));
    let decisions = graph.relationships.check_bulk(ana, &checks).await.unwrap();
    let expected = [Decision::Allowed, Decision::Allowed, Decision::NoAnswer];
    assert_eq!(decisions, expected);
    graph
        .assert(ana, &folders[17], Permission::Read, Decision::NoAnswer)
        .await;
    graph.delete(&written).await;
}

async fn a_cycle_ends(graph: &Graph) {
    let [ana, _] = &graph.users;
    let (one, two) = (new(ObjectType::Folder), new(ObjectType::Folder));
    let written = [
        Relationship::parent(one.clone(), two.clone()),
        Relationship::parent(two.clone(), one.clone()),
    ];
    graph.write(&written).await;
    graph
        .assert(ana, &one, Permission::Read, Decision::Denied)
        .await;
    graph.delete(&written).await;
}

async fn changes_can_be_repeated_and_read_back(graph: &Graph) {
    let [ana, bo] = &graph.users;
    let (document, folder) = (new(ObjectType::Document), new(ObjectType::Folder));
    let of_document = [
        Relationship::role(document.clone(), Role::Viewer, ana),
        Relationship::role(document.clone(), Role::Editor, ana),
        Relationship::role(document.clone(), Role::Owner, bo),
        Relationship::parent(document.clone(), folder.clone()),
        Relationship::parent(document.clone(), new(ObjectType::Teamspace)),
    ];
    let of_folder = Relationship::role(folder.clone(), Role::Owner, bo);
    for _ in 0..2 {
        graph.write(&of_document).await;
        graph.write(from_ref(&of_folder)).await;
    }
    let stored = graph.relationships.of_object(&document).await.unwrap();
    assert_eq!(stored, of_document.clone().into());
    for _ in 0..2 {
        let replaced = graph.try_change(&of_document[..1], &of_document[1..]).await;
        replaced.unwrap();
        let stored = graph.relationships.of_object(&document).await.unwrap();
        assert_eq!(stored, [of_document[0].clone()].into());
    }
    graph.delete(&[of_document[0].clone(), of_folder]).await;
    for object in [&document, &folder] {
        let stored = graph.relationships.of_object(object).await.unwrap();
        assert!(stored.is_empty(), "{stored:?}");
    }
}

/// That the second write is refused, and whether for its user.
fn assert_refused(result: Result<(), RelationshipError>, for_user: bool) {
    let Err(RelationshipError::RefusedOperation {
        operation,
        index,
        is_unknown_user,
        ..
    }) = result
    else {
        panic!("{result:?}");
    };
    assert_eq!((operation, index), (Operation::Write, 1));
    assert_eq!(is_unknown_user, for_user);
}

async fn a_batch_with_a_wrong_operation_changes_nothing(graph: &Graph) {
    let [ana, _] = &graph.users;
    let document = new(ObjectType::Document);
    let role = |user: &UserId| Relationship::role(document.clone(), Role::Viewer, user);
    let kept = Relationship::role(document.clone(), Role::Owner, ana);
    graph.write(from_ref(&kept)).await;
    let deletes = [kept.clone()];

    let without_account = [role(ana), role(&new_user())];
    assert_refused(graph.try_change(&without_account, &deletes).await, true);
    // A workspace is in nothing.
    let workspace = new(ObjectType::Workspace);
    let undeclared = [role(ana), Relationship::parent(workspace, document.clone())];
    assert_refused(graph.try_change(&undeclared, &deletes).await, false);
    let contradiction = [role(ana), kept.clone()];
    assert_refused(graph.try_change(&contradiction, &deletes).await, false);

    let stored = graph.relationships.of_object(&document).await.unwrap();
    assert_eq!(stored, [kept.clone()].into());
    graph.delete(&[kept]).await;
}

async fn a_call_has_between_1_and_100_items(graph: &Graph) {
    let [ana, _] = &graph.users;
    let role = || Relationship::role(new(ObjectType::Document), Role::Viewer, ana);
    let most: Vec<_> = (0..MAX_ITEMS).map(|_| role()).collect();
    graph.write(&most).await;
    graph.delete(&most).await;
    let too_many: Vec<_> = (0..=MAX_ITEMS).map(|_| role()).collect();
    let checks: Vec<_> = too_many
        .iter()
        .map(|written| check(&written.object, Permission::Read))
        .collect();
    for count in [0, MAX_ITEMS + 1] {
        let result = graph.try_change(&too_many[..count], &[]).await;
        assert!(
            matches!(result, Err(RelationshipError::Rejected(_))),
            "{result:?}"
        );
        let result = graph.relationships.check_bulk(ana, &checks[..count]).await;
        assert!(
            matches!(result, Err(RelationshipError::Rejected(_))),
            "{result:?}"
        );
    }
}

async fn a_model_must_fit_what_is_stored(graph: &Graph) {
    let [ana, _] = &graph.users;
    let written = [Relationship::role(
        new(ObjectType::Document),
        Role::Owner,
        ana,
    )];
    graph.write(&written).await;
    let mut smaller = access_model().clone();
    smaller.types.remove("document");
    let result = graph.relationships.write_model(&smaller).await;
    assert!(
        matches!(result, Err(RelationshipError::Rejected(_))),
        "{result:?}"
    );
    let installed = graph.relationships.read_model().await.unwrap();
    assert_eq!(installed.as_ref(), Some(access_model()));
    graph.delete(&written).await;
}

/// Regression: such a question was refused, which counted as no answer.
async fn nobody_has_an_id_that_is_no_uuid(graph: &Graph) {
    let check = check(&new(ObjectType::Document), Permission::Read);
    for id in ["Ana", "1"] {
        let decision = graph.relationships.check(&id.into(), &check).await;
        assert_eq!(decision, Ok(Decision::Denied), "{id}");
    }
}

async fn check_contract(graph: &Graph) {
    the_model_reads_back_as_installed(graph).await;
    a_role_has_its_permissions_and_those_of_weaker_ones(graph).await;
    a_role_on_a_folder_reaches_everything_inside(graph).await;
    a_role_on_a_teamspace_does_not_pass_through_folders(graph).await;
    an_object_in_two_others_gets_the_roles_of_both(graph).await;
    beyond_16_steps_there_is_no_answer(graph).await;
    a_cycle_ends(graph).await;
    changes_can_be_repeated_and_read_back(graph).await;
    a_batch_with_a_wrong_operation_changes_nothing(graph).await;
    a_call_has_between_1_and_100_items(graph).await;
    nobody_has_an_id_that_is_no_uuid(graph).await;
    a_model_must_fit_what_is_stored(graph).await;
}

/// Only for a graph of its own, since a model cannot be taken away again.
async fn without_a_model_there_is_no_answer(graph: &Graph) {
    let [ana, _] = &graph.users;
    assert_eq!(graph.relationships.read_model().await, Ok(None));
    let document = new(ObjectType::Document);
    let role = Relationship::role(document.clone(), Role::Viewer, ana);
    let result = graph.try_change(&[role], &[]).await;
    assert_eq!(result, Err(RelationshipError::NoModel));
    let check = check(&document, Permission::Read);
    let result = graph.relationships.check(ana, &check).await;
    assert_eq!(result, Err(RelationshipError::NoModel));
}

#[tokio::test]
async fn relationships_in_memory_keep_the_contract() {
    let graph = Graph::memory();
    without_a_model_there_is_no_answer(&graph).await;
    check_contract(&graph).await;
}

#[tokio::test]
async fn relationships_over_http_keep_the_same_contract() {
    let graph = Graph::local_server().await;
    without_a_model_there_is_no_answer(&graph).await;
    check_contract(&graph).await;
}

#[tokio::test]
async fn relationships_in_a_real_pyloros_keep_the_same_contract() {
    if let Some(graph) = Graph::pyloros() {
        check_contract(&graph).await;
    }
}

/// Random rows are brought into the graph by the relay, and then it has to give the same
/// access as the local rules.
async fn it_gives_what_the_local_rules_give(graph: &Graph) {
    graph
        .relationships
        .write_model(access_model())
        .await
        .unwrap();
    for seed in 0..5 {
        let prefix = Uuid::new_v4().simple().to_string();
        let (users, relationships) = (graph.users.to_vec(), graph.relationships.clone());
        let mut rows = RandomRows::new(seed, &prefix, users, relationships).await;
        rows.run(60).await;
        rows.verify().await;
        rows.clear().await;
        assert!(rows.seen.len() > 1);
    }
}

#[tokio::test]
async fn relationships_over_http_give_what_the_local_rules_give() {
    it_gives_what_the_local_rules_give(&Graph::local_server().await).await;
}

#[tokio::test]
async fn relationships_in_a_real_pyloros_give_what_the_local_rules_give() {
    if let Some(graph) = Graph::pyloros() {
        it_gives_what_the_local_rules_give(&graph).await;
    }
}
