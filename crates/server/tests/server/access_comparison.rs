//! `ACCESS_DECISIONS=compare` and `cyberarche access verify` in the whole service
//! (relationship-permissions spec).

use crate::empty_database::{EmptyDatabase, run_sql};
use crate::pyloros::fake_pyloros;
use crate::support::{Client, Mcp, Service, id, settings, with_tokens};
use crate::upstream::{DOWN, json as reply, serve};
use axum::Router;
use axum::extract::Request;
use cyberarche_application::authz::ComparisonReport;
use cyberarche_application::memory::StaticTokens;
use cyberarche_application::ports::identity::Claims;
use cyberarche_domain::memberships::Role;
use cyberarche_server::{
    AccessDecisions, Container, Environment, Overrides, Settings, access_setup,
    start_access_decisions, start_access_relay,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

const KEY: &str = "a-test-key-of-at-least-32-characters";
const ANA: &str = "00000000-0000-4000-8000-00000000000a";
const BO: &str = "00000000-0000-4000-8000-00000000000b";
const PATIENCE: Duration = Duration::from_secs(20);

pub fn comparing<'a>(
    database: &'a str,
    pyloros: &'a str,
    percent: &'a str,
) -> [(&'a str, &'a str); 9] {
    [
        ("backend", "postgres"),
        ("database_url", database),
        ("connector_secret_key", KEY),
        ("auth_base_url", pyloros),
        ("auth_client_id", "client"),
        ("auth_client_secret", "client-secret"),
        ("access_sync_enabled", "true"),
        ("access_decisions", "compare"),
        ("access_compare_percent", percent),
    ]
}

/// Ana, whose token is "ana", with an id as Pyloros gives them.
fn ana() -> Overrides {
    let claims = Claims {
        subject: ANA.into(),
        tenant_id: "acme".into(),
        email: Some("ana@acme.test".into()),
        scopes: BTreeSet::new(),
        is_service: false,
    };
    let tokens = StaticTokens([("ana".to_owned(), claims)].into());
    Overrides {
        tokens: Some(Arc::new(tokens)),
        ..Overrides::default()
    }
}

pub async fn migrated() -> Option<EmptyDatabase> {
    let database = EmptyDatabase::create().await?;
    cyberarche_postgres::migrate(&database.url).await.unwrap();
    Some(database)
}

/// A service that compares, and what runs besides it.
async fn start(
    database: &EmptyDatabase,
    pyloros: &str,
    percent: &str,
    overrides: Overrides,
) -> (Service, JoinSet<()>) {
    let changes = comparing(&database.url, pyloros, percent);
    let service = Service::with(&changes, overrides).await;
    let running = start_access_decisions(&service.settings, &service.container);
    assert!(!running.is_empty());
    (service, running)
}

/// What was compared, once there were so many decisions.
async fn report(service: &Service, count: u64) -> ComparisonReport {
    let comparison = service.container.services.access_comparison.as_ref();
    let mut all = ComparisonReport::default();
    let started = Instant::now();
    while all.equal + all.different + all.no_answer + all.unsettled < count {
        assert!(started.elapsed() < PATIENCE, "{all:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
        let new = comparison.unwrap().take_report();
        all.equal += new.equal;
        all.different += new.different;
        all.no_answer += new.no_answer;
        all.unsettled += new.unsettled;
    }
    all
}

/// Runs `cyberarche access verify` and returns whether it succeeded, and what it printed.
async fn verify(database: &str, pyloros: &str) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cyberarche"));
    command.args(["access", "verify"]);
    configure(&mut command, database, pyloros);
    let output = tokio::task::spawn_blocking(move || command.output().unwrap());
    let output = output.await.unwrap();
    let printed = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(printed).unwrap())
}

fn configure(command: &mut Command, database: &str, pyloros: &str) {
    command.current_dir(std::env::temp_dir());
    for (name, value) in comparing(database, pyloros, "100") {
        command.env(format!("CYBERARCHE_{}", name.to_uppercase()), value);
    }
}

/// Changes the relationships without the service knowing.
async fn tamper(pyloros: &str, batch: Value) {
    let url = format!("{pyloros}/api/v1/clients/me/rebac/relationships/batch");
    let request = reqwest::Client::new().post(url).bearer_auth("graph-token");
    let response = request.json(&batch).send().await.unwrap();
    assert_eq!(response.status(), 204);
}

/// Waits until the relay has delivered everything.
async fn delivered(service: &Service) {
    let changes = &service.container.repositories.access_changes;
    let started = Instant::now();
    while changes.waiting().await.unwrap().changes > 0 {
        assert!(started.elapsed() < PATIENCE);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[test]
fn the_settings_choose_who_decides() {
    let read = |name: &str, value: &str| {
        let variable = (format!("CYBERARCHE_{name}"), value.to_owned());
        Settings::read(&Environment::with_file([variable], ""))
    };
    let decisions = |value: &str| read("ACCESS_DECISIONS", value).map(|it| it.access_decisions);
    assert_eq!(settings(&[]).access_decisions, AccessDecisions::Local);
    assert_eq!(settings(&[]).access_compare_percent, 10);
    assert_eq!(decisions("").unwrap(), AccessDecisions::Local);
    assert_eq!(decisions("local").unwrap(), AccessDecisions::Local);
    assert_eq!(decisions("compare").unwrap(), AccessDecisions::Compare);
    assert_eq!(decisions("pyloros").unwrap(), AccessDecisions::Pyloros);
    let error = decisions("both").unwrap_err().to_string();
    assert!(error.contains("local, compare or pyloros"), "{error}");
    let percent = |value| read("ACCESS_COMPARE_PERCENT", value);
    assert_eq!(percent("100").unwrap().access_compare_percent, 100);
    for value in ["101", "-1", "some"] {
        assert!(percent(value).is_err(), "{value}");
    }
}

#[tokio::test]
async fn relationships_need_pyloros_and_a_database() {
    let build = async |changes: &[(&str, &str)]| {
        let built = Container::build(&settings(changes), with_tokens()).await;
        built.err().map(|error| format!("{error:#}"))
    };
    for decisions in ["compare", "pyloros"] {
        let error = build(&[("access_decisions", decisions)]).await.unwrap();
        let expected = format!("access_decisions={decisions} requires the postgres backend");
        assert_eq!(error, expected);
    }
    let Some(database) = migrated().await else {
        return;
    };
    for decisions in ["compare", "pyloros"] {
        let mut changes = comparing(&database.url, DOWN, "10");
        changes[7].1 = decisions;
        changes[5].1 = "";
        let error = build(&changes).await.unwrap();
        let expected = format!("access_decisions={decisions} is not possible");
        assert!(error.contains(&expected), "{error}");
        assert!(error.contains("auth_client_secret"), "{error}");
        // It starts without an answer, too.
        changes[5].1 = "client-secret";
        assert_eq!(build(&changes).await, None);
        changes[5].1 = "";
        changes[7].1 = "local";
        assert_eq!(build(&changes).await, None);
    }
}

/// Pyloros at its slowest: it accepts calls and answers after 5 seconds.
async fn slow_pyloros() -> String {
    let answer = |request: Request| async move {
        if request.uri().path().ends_with("/oauth2/token") {
            return reply(200, json!({"access_token": "t", "expires_in": 300}));
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
        reply(503, json!({}))
    };
    serve(Router::new().fallback(answer)).await
}

/// Statuses and bodies of requests that read and change, without ids and times.
async fn session(client: &Client) -> (Vec<Value>, Duration) {
    let mut slowest = Duration::ZERO;
    let mut answers = Vec::new();
    let workspace = client.workspace("WS").await;
    let teamspace = client.teamspace(&workspace).await;
    let list = format!("/teamspaces/{}/documents", id(&teamspace));
    for number in 0..10 {
        let started = Instant::now();
        let title = format!("Document {number}");
        let document = client.team_document(&teamspace, &title).await;
        let path = format!("/documents/{}", id(&document));
        let renamed = client
            .patch(&format!("{path}/title"), json!({"title": "New"}))
            .await;
        let read = client.get(&path).await;
        let refused = client.get("/documents/none").await;
        let listed = client.get(&list).await;
        slowest = slowest.max(started.elapsed());
        let count = listed.json().as_array().map(Vec::len);
        answers.push(json!([
            renamed.status,
            read.status,
            read.json()["title"],
            refused.status,
            listed.status,
            count
        ]));
    }
    (answers, slowest)
}

/// Spec scenario "Pyloros is slow". A request that waited for a single call would take a
/// second at least.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_or_absent_pyloros_changes_neither_answers_nor_response_times() {
    let Some(database) = migrated().await else {
        return;
    };
    let local = Service::on(&database).await;
    let (expected, _) = session(&local.alice()).await;
    assert_eq!(expected[9], json!([200, 200, "New", 404, 200, 10]));
    for pyloros in [slow_pyloros().await, DOWN.to_owned()] {
        let (service, running) = start(&database, &pyloros, "100", with_tokens()).await;
        let (answers, slowest) = session(&service.alice()).await;
        assert_eq!(answers, expected);
        assert!(slowest < Duration::from_secs(1), "{slowest:?}");
        let compared = report(&service, 5).await;
        assert_eq!((compared.equal, compared.different), (0, 0));
        drop(running);
        service.container.close().await;
    }
    local.container.close().await;
}

#[tokio::test]
async fn every_request_for_a_change_is_compared_over_http_and_mcp() {
    let Some(database) = migrated().await else {
        return;
    };
    let pyloros = fake_pyloros::start(&["alice".into()]).await;
    let (service, _running) = start(&database, &pyloros, "0", with_tokens()).await;
    access_setup(&service.settings).unwrap().install().await;
    let relay = start_access_relay(&service.settings, &service.container);
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    delivered(&service).await;
    let first = report(&service, 1).await;
    assert_eq!(first.different, 0);
    // Anything still under way.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let comparison = service
        .container
        .services
        .access_comparison
        .clone()
        .unwrap();
    comparison.take_report();

    let mcp = Mcp::new(&service.mcp().await).as_user("alice");
    let arguments = json!({"document_id": id(&document)});
    mcp.call("read_document", arguments).await.unwrap();
    let path = format!("/documents/{}", id(&document));
    alice.read(&path).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(comparison.take_report().is_empty());

    let title = json!({"title": "New"});
    alice
        .patch(&format!("{path}/title"), title)
        .await
        .expect(200);
    assert!(report(&service, 1).await.equal > 0);
    let arguments = json!({"workspace_id": id(&workspace), "title": "By tool"});
    mcp.call("create_document", arguments).await.unwrap();
    assert!(report(&service, 1).await.equal > 0);
    drop(relay);
    service.container.close().await;
}

/// The program as it is deployed. It ends with this value.
struct Api {
    child: Child,
    url: String,
    lines: std::sync::mpsc::Receiver<String>,
}

impl Api {
    fn start(database: &str, pyloros: &str) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cyberarche"));
        configure(&mut command, database, pyloros);
        let command = command.arg("api").env("RUST_LOG", "info");
        let command = command.env("CYBERARCHE_API_HOST", "127.0.0.1");
        let command = command.env("CYBERARCHE_API_PORT", "0");
        let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
        let log = BufReader::new(child.stderr.take().unwrap()).lines();
        let (sender, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in log.map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        let (url, _) = Self::find(&lines, "listening on ");
        let url = format!("http://{url}");
        Self { child, url, lines }
    }

    /// What follows `text` in the first line that has it, and all lines until then.
    fn find(lines: &std::sync::mpsc::Receiver<String>, text: &str) -> (String, Vec<String>) {
        let mut seen = Vec::new();
        loop {
            let line = lines.recv_timeout(PATIENCE);
            let line = line.unwrap_or_else(|_| panic!("no {text:?} in {seen:#?}"));
            seen.push(line.clone());
            if let Some((_, rest)) = line.split_once(text) {
                return (rest.to_owned(), seen);
            }
        }
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spec scenario "The graph differs", in the program with the relationships in a server
/// that speaks the interface of Pyloros.
#[tokio::test(flavor = "multi_thread")]
async fn a_difference_is_logged_without_personal_data_and_found_by_verify() {
    let Some(database) = migrated().await else {
        return;
    };
    let pyloros = fake_pyloros::start(&[ANA.into(), BO.into()]).await;
    let (service, running) = start(&database, &pyloros, "0", ana()).await;
    let problems = access_setup(&service.settings).unwrap().install().await;
    assert!(problems.is_empty(), "{problems:?}");
    let relay = start_access_relay(&service.settings, &service.container);
    let ana = service.anonymous().bearer("ana");
    let workspace = ana.workspace("Secret workspace").await;
    let teamspace = ana.teamspace(&workspace).await;
    let document = ana.team_document(&teamspace, "Secret title").await;
    service.grant(&workspace, BO, Role::Editor).await;
    delivered(&service).await;
    drop((relay, running));

    let (is_same, printed) = verify(&database.url, &pyloros).await;
    assert!(is_same, "{printed}");
    assert!(
        printed.contains("2 people, 3 objects: compared 6 pairs"),
        "{printed}"
    );

    let owner = |kind: &str, of: &Value| {
        let user = json!({"type": "user", "id": ANA});
        json!({"object": {"type": kind, "id": id(of)}, "relation": "owner", "subject": user})
    };
    let roles = [
        owner("workspace", &workspace),
        owner("teamspace", &teamspace),
    ];
    tamper(&pyloros, json!({"writes": [], "deletes": roles})).await;
    let (is_same, printed) = verify(&database.url, &pyloros).await;
    assert!(!is_same, "{printed}");
    let expected = format!(
        "different: user {ANA}, document {}: owner by the rows (owner of teamspace {}, owner of workspace {}), none by",
        id(&document),
        id(&teamspace),
        id(&workspace)
    );
    assert!(printed.contains(&expected), "{printed}");
    assert!(!printed.contains("Secret") && !printed.contains(BO));

    let key = ana.create("/api-keys", json!({"name": "Key"})).await;
    let secret = key["secret"].as_str().unwrap();
    let api = Api::start(&database.url, &pyloros);
    let client = Client::new(&api.url).bearer(secret);
    let path = format!("/documents/{}", id(&document));
    assert_eq!(client.read(&path).await["title"], "Secret title");
    let (fields, lines) = Api::find(&api.lines, "access decisions differ");
    for field in [
        "object_type=\"document\"",
        &format!("object=\"{}\"", id(&document)),
        &format!("user=\"{ANA}\""),
        "local=\"owner\"",
        &format!("owner of workspace {}", id(&workspace)),
    ] {
        assert!(fields.contains(field), "{field} is not in {fields}");
    }
    let lines = lines.join("\n");
    for private in [
        "Secret",
        "acme.test",
        secret,
        "client-secret",
        "graph-token",
    ] {
        assert!(!lines.contains(private), "{private} is in {lines}");
    }
    service.container.close().await;
}

#[tokio::test]
async fn verify_does_not_pass_without_answers_or_before_everything_is_delivered() {
    let Some(database) = migrated().await else {
        return;
    };
    let service = Service::with(&comparing(&database.url, DOWN, "0"), ana()).await;
    service.anonymous().bearer("ana").workspace("WS").await;
    let (is_same, printed) = verify(&database.url, DOWN).await;
    assert!(!is_same);
    assert!(printed.contains("1 objects are queued"), "{printed}");
    run_sql(&database.url, "DELETE FROM access_changes".into()).await;
    let (is_same, printed) = verify(&database.url, DOWN).await;
    assert!(!is_same);
    let expected = format!("no answer: user {ANA}, workspace ");
    assert!(printed.contains(&expected), "{printed}");
    service.container.close().await;
}
