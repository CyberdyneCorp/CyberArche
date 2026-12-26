//! `ACCESS_DECISIONS=pyloros` in the whole service (relationship-permissions spec). No
//! relay runs in these tests, so only requests deliver changes.

use crate::access_comparison::{comparing, migrated};
use crate::empty_database::{EmptyDatabase, run_sql};
use crate::pyloros::fake_pyloros;
use crate::support::{Client, Mcp, Service, edit, id, ids, pluck, with_tokens};
use crate::upstream::{json as reply, serve};
use crate::ws_relay::{attentive, connect};
use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::MemoryBus;
use cyberarche_application::ports::bus::PeerBus;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, ObjectType};
use cyberarche_server::{Overrides, access_setup, access_sync, start_access_decisions};
use reqwest::Method;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio::time::timeout;

const WORKING: u8 = 0;
/// Answers about access, but takes no changes.
const READ_ONLY: u8 = 1;
const DOWN: u8 = 2;
/// Takes changes without ever answering.
const SILENT: u8 = 3;
/// Refuses one change and works again.
const HICCUP: u8 = 4;

/// Stands in front of the fake Pyloros and can be made to fail.
struct Front {
    upstream: String,
    state: Arc<AtomicU8>,
    /// How many calls asked for decisions.
    questions: Arc<AtomicUsize>,
}

async fn forward(State(front): State<Arc<Front>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path_and_query().unwrap().as_str().to_owned();
    let is_change = path.ends_with("/relationships/batch");
    if path.ends_with("/check/bulk") {
        front.questions.fetch_add(1, Ordering::SeqCst);
    }
    let state = front.state.load(Ordering::SeqCst);
    if state == SILENT && is_change {
        std::future::pending::<()>().await;
    }
    if state == HICCUP && is_change {
        front.state.store(WORKING, Ordering::SeqCst);
        return reply(503, json!({}));
    }
    if state == DOWN || (state == READ_ONLY && is_change) {
        return reply(503, json!({}));
    }
    let body = to_bytes(body, usize::MAX).await.unwrap();
    let url = format!("{}{path}", front.upstream);
    let sent = reqwest::Client::new().request(parts.method, url);
    let answer = sent.headers(parts.headers).body(body).send().await.unwrap();
    let status = answer.status();
    let headers = [("content-type", "application/json")];
    (status, headers, answer.bytes().await.unwrap()).into_response()
}

struct Setup {
    service: Service,
    database: EmptyDatabase,
    state: Arc<AtomicU8>,
    questions: Arc<AtomicUsize>,
    pyloros: String,
}

impl Setup {
    async fn new() -> Option<Self> {
        let database = migrated().await?;
        let people = ["alice", "bob", "carol"].map(Into::into);
        let state = Arc::new(AtomicU8::new(WORKING));
        let questions = Arc::<AtomicUsize>::default();
        let front = Front {
            upstream: fake_pyloros::start(&people).await,
            state: state.clone(),
            questions: questions.clone(),
        };
        let front = Router::new().fallback(forward).with_state(Arc::new(front));
        let pyloros = serve(front).await;
        let service = process(&database, &pyloros, with_tokens()).await;
        let problems = access_setup(&service.settings).unwrap().install().await;
        assert!(problems.is_empty(), "{problems:?}");
        Some(Self {
            service,
            database,
            state,
            questions,
            pyloros,
        })
    }

    /// Another process of the same deployment, which hears of changes over this bus.
    async fn another(&self, bus: Arc<dyn PeerBus>) -> (Service, JoinSet<()>) {
        let overrides = Overrides {
            bus: Some(bus),
            ..with_tokens()
        };
        let service = process(&self.database, &self.pyloros, overrides).await;
        let running = start_access_decisions(&service.settings, &service.container);
        // Until it hears of changes.
        tokio::time::sleep(Duration::from_millis(50)).await;
        (service, running)
    }

    /// The number of calls for decisions since the last time.
    fn questions(&self) -> usize {
        self.questions.swap(0, Ordering::SeqCst)
    }

    fn turn(&self, state: u8) {
        self.state.store(state, Ordering::SeqCst);
    }

    /// Nothing about the object is left for the relay.
    async fn assert_delivered(&self, kind: ObjectType, id: &str, after: &str) {
        let changes = &self.service.container.repositories.access_changes;
        let queued = changes.queued(&[ObjectRef::new(kind, id)]).await;
        assert_eq!(queued.unwrap(), [], "after {after}");
    }

    /// Does what the relay would do, also after failed attempts.
    async fn relay(&self) {
        let relay = access_sync(&self.service.settings, &self.service.container).unwrap();
        let changes = &self.service.container.repositories.access_changes;
        let started = Instant::now();
        while changes.waiting().await.unwrap().changes > 0 {
            assert!(started.elapsed() < Duration::from_secs(20));
            relay.deliver_waiting().await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

async fn process(database: &EmptyDatabase, pyloros: &str, overrides: Overrides) -> Service {
    let mut changes = comparing(&database.url, pyloros, "0");
    changes[7].1 = "pyloros";
    Service::with(&changes, overrides).await
}

fn person(user: &str, role: &str) -> Value {
    json!({"user_id": user, "role": role})
}

#[tokio::test]
async fn each_change_is_delivered_by_its_own_request() {
    use ObjectType::{Document, Folder, Teamspace, Workspace};
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let done = async |method: Method, path: String, body: Value, kind, id: &str| {
        let body = (!body.is_null()).then_some(body);
        let reply = alice.send(method.clone(), &path, body).await;
        let text = String::from_utf8_lossy(&reply.body);
        assert!(
            (200..300).contains(&reply.status),
            "{method} {path}: {text}"
        );
        setup
            .assert_delivered(kind, id, &format!("{method} {path}"))
            .await;
    };
    let nothing = || Value::Null;

    let workspace = alice.workspace("WS").await;
    let ws = id(&workspace);
    setup.assert_delivered(Workspace, ws, "creation").await;
    let invites = format!("/workspaces/{ws}/invites");
    done(
        Method::POST,
        invites,
        person("bob", "viewer"),
        Workspace,
        ws,
    )
    .await;
    let bob = format!("/workspaces/{ws}/members/bob");
    let role = json!({"role": "editor"});
    done(Method::PATCH, bob.clone(), role, Workspace, ws).await;
    done(Method::DELETE, bob, nothing(), Workspace, ws).await;

    let teamspace = alice.teamspace(&workspace).await;
    let ts = id(&teamspace);
    setup.assert_delivered(Teamspace, ts, "creation").await;
    let members = format!("/teamspaces/{ts}/members");
    let bob = person("bob", "viewer");
    done(Method::POST, members.clone(), bob, Teamspace, ts).await;
    let member = format!("{members}/bob");
    done(Method::DELETE, member, nothing(), Teamspace, ts).await;

    let folders = format!("/workspaces/{ws}/folders");
    let folder = alice.create(&folders, json!({"name": "F"})).await;
    let f = id(&folder);
    setup.assert_delivered(Folder, f, "creation").await;
    let grants = format!("/folders/{f}/grants");
    let bob = person("bob", "viewer");
    done(Method::POST, grants.clone(), bob, Folder, f).await;
    done(
        Method::DELETE,
        format!("{grants}/bob"),
        nothing(),
        Folder,
        f,
    )
    .await;
    let place = json!({"teamspace_id": ts});
    done(
        Method::POST,
        format!("/folders/{f}/location"),
        place,
        Folder,
        f,
    )
    .await;

    let document = alice.document(&workspace, "D").await;
    let d = id(&document);
    setup.assert_delivered(Document, d, "creation").await;
    let grants = format!("/documents/{d}/grants");
    let bob = person("bob", "viewer");
    done(Method::POST, grants.clone(), bob, Document, d).await;
    done(
        Method::DELETE,
        format!("{grants}/bob"),
        nothing(),
        Document,
        d,
    )
    .await;
    let place = json!({"folder_id": f});
    done(
        Method::POST,
        format!("/documents/{d}/location"),
        place,
        Document,
        d,
    )
    .await;
    done(
        Method::DELETE,
        format!("/documents/{d}"),
        nothing(),
        Document,
        d,
    )
    .await;
    done(
        Method::DELETE,
        format!("/documents/{d}/trash"),
        nothing(),
        Document,
        d,
    )
    .await;

    done(
        Method::DELETE,
        format!("/folders/{f}"),
        nothing(),
        Folder,
        f,
    )
    .await;
    done(
        Method::DELETE,
        format!("/teamspaces/{ts}"),
        nothing(),
        Teamspace,
        ts,
    )
    .await;
    // Everything that the requests did not deliver would be here.
    let changes = &setup.service.container.repositories.access_changes;
    assert_eq!(changes.waiting().await.unwrap().changes, 0);
}

/// Statuses of a person's requests for a document of theirs and for the list with it.
async fn seen(client: &Client, document: &str) -> (u16, Option<bool>) {
    let read = client.get(&format!("/documents/{document}")).await;
    let list = client.get("/shared").await;
    let is_listed = (list.status == 200).then(|| ids(&list.json()).contains(&document));
    (read.status, is_listed)
}

/// Spec scenario "Removal while deliveries are held up".
#[tokio::test]
async fn removed_access_ends_with_the_relay_stopped_and_pyloros_unreachable() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let (alice, bob) = (setup.service.alice(), setup.service.user("bob"));
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let d = id(&document);
    let grants = format!("/documents/{d}/grants");
    let rows = &setup.service.container.repositories.memberships;

    // The relay is stopped, and Pyloros takes no change.
    alice.create(&grants, person("bob", "editor")).await;
    assert_eq!(seen(&bob, d).await, (200, Some(true)));
    setup.turn(READ_ONLY);
    let started = Instant::now();
    let removed = alice.delete(&format!("{grants}/bob")).await;
    assert_eq!(removed.status, 204);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(seen(&bob, d).await, (403, Some(false)));

    // Access that is given waits.
    let carol = setup.service.user("carol");
    alice.create(&grants, person("carol", "viewer")).await;
    assert_eq!(seen(&carol, d).await, (403, Some(false)));
    setup.turn(WORKING);
    setup.relay().await;
    assert_eq!(seen(&carol, d).await, (200, Some(true)));

    // Nobody delivers at all, as for a removal by the database itself.
    alice.create(&grants, person("bob", "viewer")).await;
    assert_eq!(seen(&bob, d).await, (200, Some(true)));
    let remove = async || {
        let removed = rows.remove_document_grant(&d.into(), &"bob".into()).await;
        assert!(removed.unwrap());
    };
    remove().await;
    assert_eq!(seen(&bob, d).await, (403, Some(false)));

    // Pyloros is unreachable. What the rows deny is known; the rest is not.
    alice.create(&grants, person("bob", "viewer")).await;
    assert_eq!(seen(&bob, d).await, (200, Some(true)));
    setup.turn(DOWN);
    assert_eq!(seen(&bob, d).await.0, 503);
    remove().await;
    assert_eq!(seen(&bob, d).await.0, 403);
    assert_eq!(seen(&alice, d).await.0, 503);
    // Not even an owner can change something then.
    let refused = alice.post(&grants, person("carol", "viewer")).await;
    assert_eq!(refused.status, 503);
    assert_eq!(setup.service.anonymous().get("/health").await.status, 200);
}

/// Spec requirement "Returning to local rules".
#[tokio::test]
async fn the_way_back_keeps_every_change() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let grants = format!("/documents/{}/grants", id(&document));
    alice.create(&grants, person("bob", "viewer")).await;
    setup.turn(READ_ONLY);
    alice.create(&grants, person("carol", "viewer")).await;
    assert_eq!(alice.delete(&format!("{grants}/bob")).await.status, 204);
    setup.turn(DOWN);
    let local = Service::on(&setup.database).await;
    let path = format!("/documents/{}", id(&document));
    for (user, status) in [("alice", 200), ("bob", 403), ("carol", 200)] {
        assert_eq!(local.user(user).get(&path).await.status, status, "{user}");
    }
}

/// What answers without a decision about access: the caller's own things, what the whole
/// organization sees, and services that are not configured here.
const NEEDS_NO_ANSWER: &[&str] = &[
    "200 /api/v1/health",
    "200 /api/v1/api-keys",
    "200 /api/v1/workspaces",
    "200 /api/v1/workspaces/{workspace_id}",
    "200 /api/v1/org/users",
    "422 /api/v1/meetings",
    "200 /api/v1/workspaces/{workspace_id}/google/status",
    "404 /api/v1/workspaces/{workspace_id}/google/connect",
    "404 /api/v1/google/callback",
    "200 /api/v1/notifications",
    "200 /api/v1/notifications/unread-count",
    "200 /api/v1/notification-preferences",
    "200 /api/v1/push/vapid-public-key",
];

/// Spec requirement "Unknown answers never decide access", for every request that reads.
#[tokio::test]
async fn without_an_answer_every_request_that_reads_is_refused() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let teamspace = alice.teamspace(&workspace).await;
    let folders = format!("/workspaces/{}/folders", id(&workspace));
    let folder = alice.create(&folders, json!({"name": "F"})).await;
    let document = alice.team_document(&teamspace, "Plan").await;
    let mine = alice.document(&workspace, "Plan of my own").await;
    let place = json!({"folder_id": id(&folder)});
    let location = format!("/documents/{}/location", id(&mine));
    alice.post(&location, place).await.expect(200);
    let collections = format!("/workspaces/{}/collections", id(&workspace));
    let collection = json!({"name": "Tasks", "teamspace_id": id(&teamspace)});
    let collection = alice.create(&collections, collection).await;
    let views = format!("/collections/{}/views", id(&collection));
    let view = json!({"name": "All", "kind": "table"});
    let view = alice.create(&views, view).await;
    // Something that another person shares with Alice.
    let bob = setup.service.user("bob");
    let other = bob.workspace("Other").await;
    let folders = format!("/workspaces/{}/folders", id(&other));
    let shared = bob.create(&folders, json!({"name": "F"})).await;
    let grants = format!("/folders/{}/grants", id(&shared));
    bob.create(&grants, person("alice", "viewer")).await;
    let shared = bob.document(&other, "D").await;
    let grants = format!("/documents/{}/grants", id(&shared));
    bob.create(&grants, person("alice", "viewer")).await;
    let favorite = json!({"document_id": id(&document)});
    alice.post("/favorites", favorite).await;
    let description = alice.raw(Method::GET, "/openapi.json", None).await.json();
    setup.turn(DOWN);
    let mut answered = Vec::new();
    for (path, operations) in description["paths"].as_object().unwrap() {
        if operations.get("get").is_none() {
            continue;
        }
        let real = path
            .replace("{workspace_id}", id(&workspace))
            .replace("{teamspace_id}", id(&teamspace))
            .replace("{folder_id}", id(&folder))
            .replace("{collection_id}", id(&collection))
            .replace("{view_id}", id(&view))
            .replace("{document_id}", id(&document));
        let query = format!("?workspace_id={}&q=plan&from=x&groups=x", id(&workspace));
        let reply = alice
            .raw(Method::GET, &format!("{real}{query}"), None)
            .await;
        if reply.status != 503 {
            answered.push(format!("{} {path}", reply.status));
        }
    }
    assert_eq!(answered, NEEDS_NO_ANSWER);
}

#[tokio::test]
async fn without_an_answer_tools_and_live_connections_say_try_again() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let service = &setup.service;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "Plan").await;
    let mcp = Mcp::new(&service.mcp().await).as_user("alice");
    let mut open = service.sync(&document, "alice").await;
    setup.turn(DOWN);

    let (ws, d) = (id(&workspace), id(&document));
    let block = json!([{"id": "b", "type": "paragraph", "data": {"text": "x"}}]);
    for (tool, arguments) in [
        ("search_documents", json!({"query": "plan"})),
        ("read_document", json!({"document_id": d})),
        ("list_teamspaces", json!({"workspace_id": ws})),
        ("create_document", json!({"workspace_id": ws, "title": "T"})),
        ("insert_blocks", json!({"document_id": d, "blocks": block})),
    ] {
        let error = mcp.call(tool, arguments).await.unwrap_err();
        let reason = "access cannot be checked right now, try again";
        assert_eq!(error, format!("Error calling tool '{tool}': {reason}"));
    }

    // Regression: these closed as if the server had failed.
    open.send_update(&edit("b1", "text")).await;
    assert_eq!(open.close_code_after_all().await, 1013);
    assert_eq!(
        service.sync(&document, "alice").await.close_code().await,
        1013
    );
}

/// Everything about one organization that a second person may do, with both settings.
#[tokio::test]
async fn it_gives_the_same_access_as_the_local_rules() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let service = &setup.service;
    let running = start_access_decisions(&service.settings, &service.container);
    assert!(!running.is_empty());
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let teamspace = alice.teamspace(&workspace).await;
    let shared = alice.team_document(&teamspace, "Shared").await;
    let private = alice.document(&workspace, "Private").await;
    // As storage does without a request.
    service.grant(&workspace, "bob", Role::Commenter).await;
    setup.relay().await;
    let local = Service::on(&setup.database).await;
    for (user, document, status) in [
        ("bob", &shared, 200),
        ("bob", &private, 403),
        ("carol", &shared, 403),
        ("mallory", &shared, 404),
    ] {
        let path = format!("/documents/{}", id(document));
        for service in [service, &local] {
            let read = service.user(user).get(&path).await;
            assert_eq!(read.status, status, "{user} {}", document["title"]);
        }
    }
}

const MOST_FOR_A_CONNECTION: Duration = Duration::from_secs(2);

fn access(role: &str) -> Value {
    json!({"type": "access", "role": role})
}

/// Spec scenario "Removal reaches another process", with and without the message.
#[tokio::test]
async fn a_remembered_decision_ends_with_a_change_through_another_process() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let grants = format!("/documents/{}/grants", id(&document));
    let path = format!("/documents/{}", id(&document));
    let [shared, own] = [(); 2].map(|()| Arc::new(MemoryBus::default()));
    let (one, _running) = setup.another(shared.clone()).await;
    let one = one.alice();
    for (bus, is_told) in [(shared as Arc<dyn PeerBus>, true), (own as _, false)] {
        one.create(&grants, person("bob", "viewer")).await;
        let (two, _running) = setup.another(bus).await;
        let bob = two.user("bob");
        let read = async || bob.get(&path).await.status;
        setup.questions();
        let began = Instant::now();
        assert_eq!([read().await, read().await], [200, 200]);
        assert_eq!(setup.questions(), 1);

        assert_eq!(one.delete(&format!("{grants}/bob")).await.status, 204);
        if is_told {
            // The message is handled in the background.
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(read().await, 403);
            continue;
        }
        while read().await == 200 {
            assert!(began.elapsed() < Duration::from_secs(6));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(began.elapsed() > Duration::from_secs(4), "not remembered");
    }
}

/// Spec requirement "Changed access reaches open connections at once". The regular check
/// comes after 20 seconds only.
#[tokio::test]
async fn open_connections_on_every_process_follow_a_change_at_once() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let bus = Arc::new(MemoryBus::default());
    let (one, _running) = setup.another(bus.clone()).await;
    let (two, _also) = setup.another(bus).await;
    let alice = one.alice();
    let workspace = alice.workspace("WS").await;
    let folders = format!("/workspaces/{}/folders", id(&workspace));
    let folder = alice.create(&folders, json!({"name": "F"})).await;
    let document = alice.document(&workspace, "D").await;
    let place = json!({"folder_id": id(&folder)});
    let location = format!("/documents/{}/location", id(&document));
    alice.post(&location, place).await.expect(200);
    let grants = format!("/folders/{}/grants", id(&folder));
    let editor = person("bob", "editor");
    alice.create(&grants, editor.clone()).await;
    let connections = async || {
        [
            connect(&one.url, &document, "bob").await,
            connect(&two.url, &document, "bob").await,
        ]
    };

    // Changed.
    let mut open = connections().await;
    let mut owner = connect(&two.url, &document, "alice").await;
    alice.create(&grants, person("bob", "viewer")).await;
    let changed = Instant::now();
    for connection in &mut open {
        assert_eq!(connection.notice().await, access("viewer"));
    }
    assert!(changed.elapsed() < MOST_FOR_A_CONNECTION);

    // Removed.
    let removed = alice.delete(&format!("{grants}/bob")).await;
    assert_eq!(removed.status, 204);
    let changed = Instant::now();
    for connection in &mut open {
        assert_eq!(connection.close_code_after_all().await, 4403);
    }
    assert!(changed.elapsed() < MOST_FOR_A_CONNECTION);

    // With a folder that is deleted, whose documents go to the trash.
    alice.create(&grants, editor).await;
    let mut open = connections().await;
    let deleted = alice.delete(&format!("/folders/{}", id(&folder))).await;
    assert_eq!(deleted.status, 204);
    let changed = Instant::now();
    for connection in &mut open {
        assert_eq!(connection.close_code_after_all().await, 4404);
    }
    assert_eq!(owner.close_code_after_all().await, 4404);
    assert!(changed.elapsed() < MOST_FOR_A_CONNECTION);
}

/// Items in a folder of another workspace are from before places were checked.
#[tokio::test]
async fn a_change_reaches_the_other_workspaces_that_it_matters_in() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let (service, _running) = setup.another(Arc::<MemoryBus>::default()).await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let other = alice.workspace("Other").await;
    let folders = format!("/workspaces/{}/folders", id(&workspace));
    for is_deleted in [false, true] {
        let folder = alice.create(&folders, json!({"name": "F"})).await;
        let document = alice.document(&other, "D").await;
        let (d, f) = (id(&document), id(&folder));
        let misplace = format!("UPDATE documents SET folder_id = '{f}' WHERE id = '{d}'");
        run_sql(&setup.database.url, misplace).await;
        setup.relay().await;
        let grants = format!("/folders/{f}/grants");
        alice.create(&grants, person("bob", "viewer")).await;
        let mut open = connect(&service.url, &document, "bob").await;
        let (path, code) = match is_deleted {
            false => (format!("{grants}/bob"), 4403),
            true => (format!("/folders/{f}"), 4404),
        };
        assert_eq!(alice.delete(&path).await.status, 204);
        let changed = Instant::now();
        assert_eq!(open.close_code_after_all().await, code);
        assert!(changed.elapsed() < MOST_FOR_A_CONNECTION);
    }
}

/// Regression: only the workspaces of what is in the teamspace itself were told, not those
/// of what is in its folders.
#[tokio::test]
async fn a_deleted_teamspace_reaches_what_was_in_its_folders() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let (service, _running) = setup.another(Arc::<MemoryBus>::default()).await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let other = alice.workspace("Other").await;
    let teamspace = alice.teamspace(&workspace).await;
    let folders = format!("/workspaces/{}/folders", id(&workspace));
    let folder = json!({"name": "F", "teamspace_id": id(&teamspace)});
    let folder = alice.create(&folders, folder).await;
    let document = alice.document(&other, "D").await;
    let (d, f) = (id(&document), id(&folder));
    let misplace = format!("UPDATE documents SET folder_id = '{f}' WHERE id = '{d}'");
    run_sql(&setup.database.url, misplace).await;
    setup.relay().await;
    let grants = format!("/folders/{f}/grants");
    alice.create(&grants, person("bob", "viewer")).await;
    let bob = service.user("bob");
    assert_eq!(seen(&bob, d).await.0, 200);
    let mut open = connect(&service.url, &document, "bob").await;

    let path = format!("/teamspaces/{}", id(&teamspace));
    assert_eq!(alice.delete(&path).await.status, 204);
    let changed = Instant::now();
    assert_eq!(open.close_code_after_all().await, 4403);
    assert!(changed.elapsed() < MOST_FOR_A_CONNECTION);
    setup.relay().await;
    assert_eq!(seen(&bob, d).await.0, 403);
}

fn titles(documents: &Value) -> Vec<&str> {
    pluck(documents, "title")
}

/// Regression: the creator was refused before the new document was delivered, so an import
/// ended halfway and left an empty document, and another one each time it was repeated.
#[tokio::test]
async fn an_import_is_complete_or_leaves_nothing() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let ws = id(&workspace);
    let (import, list) = (
        format!("/workspaces/{ws}/import"),
        format!("/workspaces/{ws}/private"),
    );
    let send = || alice.upload(&import, "notes.md", b"# Hello\n\nText", "text/markdown");

    setup.turn(HICCUP);
    let imported = send().await;
    let text = String::from_utf8_lossy(&imported.body);
    assert!((200..300).contains(&imported.status), "{text}");
    assert_eq!(titles(&alice.read(&list).await), ["Hello"]);

    for state in [READ_ONLY, SILENT] {
        setup.turn(state);
        assert_eq!(send().await.status, 503);
        setup.turn(WORKING);
        setup.relay().await;
        assert_eq!(titles(&alice.read(&list).await), ["Hello"]);
        let trash = alice.read(&format!("/workspaces/{ws}/trash")).await;
        assert_eq!(titles(&trash), [""; 0]);
    }
}

/// Regression: the run was recorded as denied and used up, with an empty document left.
#[tokio::test]
async fn a_scheduled_agent_waits_when_its_document_cannot_be_delivered() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let tasks = format!("/workspaces/{}/agent/tasks", id(&workspace));
    let task = json!({"name": "Weekly", "instruction": "digest", "schedule_cron": "0 9 * * 1"});
    let task = alice.create(&tasks, task).await;
    let rows = &setup.service.container.repositories.scheduled_agents;
    let stored = async || {
        let found = rows.get(&"acme".into(), &id(&task).into()).await;
        found.unwrap().unwrap()
    };
    setup.turn(READ_ONLY);
    let cases = &setup.service.container.cases.scheduled_agents;
    let task_row = stored().await;
    cases.execute_task(&task_row, "schedule").await.unwrap();
    setup.turn(WORKING);
    let runs = format!("{tasks}/{}/runs", id(&task));
    assert_eq!(alice.read(&runs).await, json!([]));
    let waits = stored().await.next_run_at.unwrap() - chrono::Utc::now();
    assert!((280..=300).contains(&waits.num_seconds()), "{waits}");
    let list = format!("/workspaces/{}/private", id(&workspace));
    assert_eq!(alice.read(&list).await, json!([]));
}

/// Regression: a mention of somebody whose id is no UUID was refused with every repetition.
#[tokio::test]
async fn a_mention_of_nobody_does_not_hold_up_a_comment() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let comments = format!("/documents/{}/comments", id(&document));
    let comment = json!({"block_id": "b", "body": "please check @[Ana] and @[1]"});
    alice.create(&comments, comment).await;
}

/// Regression: a client that gave up while a change was delivered left the rest undone.
#[tokio::test]
async fn what_is_stored_is_complete_before_the_wait_for_its_delivery() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let ws = id(&workspace);
    let teamspace = alice.teamspace(&workspace).await;
    let parent = alice.team_document(&teamspace, "Parent").await;
    for title in ["A", "B"] {
        let child = json!({"workspace_id": ws, "title": title, "parent_id": id(&parent)});
        alice.create("/documents", child).await;
    }
    let moved = alice.document(&workspace, "Moved").await;
    let collections = format!("/workspaces/{ws}/collections");
    let collection = alice.create(&collections, json!({"name": "Tasks"})).await;
    let caller = CallerContext::new("alice", "acme");
    let cases = &setup.service.container.cases;
    let gives_up = Duration::from_millis(500);

    setup.turn(SILENT);
    let collection = id(&collection).into();
    let added = cases.collections.add_row(&caller, &collection, "Row");
    assert!(timeout(gives_up, added).await.is_err());
    let (id_of_moved, parent) = (id(&moved).into(), Some(id(&parent).into()));
    let documents = &cases.documents;
    let moving = documents.move_to(&caller, &id_of_moved, parent.clone(), 0);
    assert!(timeout(gives_up, moving).await.is_err());

    setup.turn(WORKING);
    let rows = cases.collections.list_rows(&caller, &collection).await;
    let rows: Vec<_> = rows.unwrap().into_iter().map(|(_, title)| title).collect();
    assert_eq!(rows, ["Row"]);
    let stored = &setup.service.container.repositories.documents;
    let children = stored
        .children(&caller.tenant_id, &ws.into(), parent.as_ref())
        .await
        .unwrap();
    let children: Vec<_> = children
        .iter()
        .map(|child| (child.title.as_str(), child.position))
        .collect();
    assert_eq!(children, [("Moved", 0), ("A", 1), ("B", 2)]);
}

/// Regression: sorting made every process forget its decisions about the workspace and
/// check all of its open connections.
#[tokio::test]
async fn only_a_move_to_another_place_is_news() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let teamspace = alice.teamspace(&workspace).await;
    let first = alice.document(&workspace, "A").await;
    alice.document(&workspace, "B").await;
    let graph = setup.service.container.services.access_graph.as_ref();
    let news = &graph.unwrap().news;
    let path = format!("/documents/{}", id(&first));
    let is_news = async |path: String, body: Value| {
        let mut listener = news.listen();
        alice.post(&path, body).await.expect(200);
        let ws = id(&workspace).into();
        let heard = timeout(Duration::from_millis(100), listener.changed(&ws));
        heard.await.is_ok()
    };
    let sorted = json!({"parent_id": null, "position": 1});
    assert!(!is_news(format!("{path}/move"), sorted).await);
    let location = format!("{path}/location");
    let place = json!({"teamspace_id": id(&teamspace)});
    assert!(is_news(location.clone(), place.clone()).await);
    assert!(!is_news(location, place).await);
}

/// Pyloros does not know of links.
#[tokio::test]
async fn a_revoked_link_ends_its_open_connections_at_once() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let (service, _running) = setup.another(Arc::<MemoryBus>::default()).await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let links = format!("/documents/{}/share-links", id(&document));
    let link = alice.create(&links, json!({"permission": "view"})).await;
    let bob = service.user("bob");
    let opened = bob.act(&format!("/share-links/{}/open", id(&link))).await;
    assert_eq!(opened.status, 200);
    let mut open = connect(&service.url, &document, "bob").await;
    let revoked = alice.delete(&format!("{links}/{}", id(&link))).await;
    assert!((200..300).contains(&revoked.status));
    let changed = Instant::now();
    assert_eq!(open.close_code_after_all().await, 4403);
    assert!(changed.elapsed() < MOST_FOR_A_CONNECTION);
}

/// Spec scenarios "The notification is lost" and "No answer".
#[tokio::test]
async fn a_connection_is_checked_without_the_news_and_ends_without_an_answer() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let alice = setup.service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let grants = format!("/documents/{}/grants", id(&document));
    alice.create(&grants, person("bob", "viewer")).await;
    let (deaf, _running) = setup.another(Arc::<MemoryBus>::default()).await;
    let url = attentive(&deaf, deaf.container.cases.clone()).await;
    let mut open = connect(&url, &document, "bob").await;
    let removed = alice.delete(&format!("{grants}/bob")).await;
    assert_eq!(removed.status, 204);
    assert_eq!(open.close_code_after_all().await, 4403);

    // A change is news as well when Pyloros is down. Here it reaches only one of both.
    alice.create(&grants, person("bob", "viewer")).await;
    let mut open = connect(&setup.service.url, &document, "bob").await;
    let mut owner = connect(&setup.service.url, &document, "alice").await;
    setup.turn(DOWN);
    let rows = &setup.service.container.repositories.memberships;
    let (document, bob) = (id(&document).into(), "bob".into());
    let removed = rows.remove_document_grant(&document, &bob).await;
    assert!(removed.unwrap());
    let news = setup.service.container.services.access_graph.as_ref();
    let news = &news.unwrap().news;
    news.publish(&[id(&workspace).into()]).await;
    let changed = Instant::now();
    assert_eq!(open.close_code_after_all().await, 4403);
    assert_eq!(owner.close_code_after_all().await, 1013);
    assert!(changed.elapsed() < Duration::from_secs(4));
}

/// With the other settings nothing is remembered and connections are checked as before.
#[tokio::test]
async fn only_deciding_by_the_graph_tells_of_changes() {
    let local = Service::start().await;
    assert!(local.container.services.access_graph.is_none());
    let state = cyberarche_server::api_state(&local.settings, &local.container);
    assert!(state.access_news.is_none());
}
