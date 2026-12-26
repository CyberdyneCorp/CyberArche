//! `ACCESS_DECISIONS=pyloros` in the whole service (relationship-permissions spec). No
//! relay runs in these tests, so only requests deliver changes.

use crate::access_comparison::{comparing, migrated};
use crate::empty_database::EmptyDatabase;
use crate::pyloros::fake_pyloros;
use crate::support::{Client, Mcp, Service, edit, id, ids, with_tokens};
use crate::upstream::{json as reply, serve};
use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, ObjectType};
use cyberarche_server::{access_setup, access_sync, start_access_decisions};
use reqwest::Method;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

const WORKING: u8 = 0;
/// Answers about access, but takes no changes.
const READ_ONLY: u8 = 1;
const DOWN: u8 = 2;

/// Stands in front of the fake Pyloros and can be made to fail.
struct Front {
    upstream: String,
    state: Arc<AtomicU8>,
}

async fn forward(State(front): State<Arc<Front>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path_and_query().unwrap().as_str().to_owned();
    let is_change = path.ends_with("/relationships/batch");
    let state = front.state.load(Ordering::SeqCst);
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
}

impl Setup {
    async fn new() -> Option<Self> {
        let database = migrated().await?;
        let people = ["alice", "bob", "carol"].map(Into::into);
        let state = Arc::new(AtomicU8::new(WORKING));
        let front = Front {
            upstream: fake_pyloros::start(&people).await,
            state: state.clone(),
        };
        let front = Router::new().fallback(forward).with_state(Arc::new(front));
        let mut changes = comparing(&database.url, "", "0");
        let url = serve(front).await;
        changes[3].1 = &url;
        changes[7].1 = "pyloros";
        let service = Service::with(&changes, with_tokens()).await;
        let problems = access_setup(&service.settings).unwrap().install().await;
        assert!(problems.is_empty(), "{problems:?}");
        Some(Self {
            service,
            database,
            state,
        })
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
