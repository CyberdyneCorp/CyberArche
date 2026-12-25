//! The workers keep the relationships in Pyloros in step with the stored access, if
//! that is enabled (relationship-permissions spec). A local server stands in for it.

use crate::empty_database::EmptyDatabase;
use crate::support::{Service, id, settings};
use crate::upstream::{Request, Server, json};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use cyberarche_domain::memberships::Role;
use cyberarche_server::{Settings, start_access_relay, until_comparison};
use serde_json::{Value, json as value};
use std::process::Command;
use std::time::Duration;

const KEY: &str = "a-test-key-of-at-least-32-characters";
const BATCH_PATH: &str = "/api/v1/clients/me/rebac/relationships/batch";
/// Longer than the pause between two looks at the queue.
const QUIET: Duration = Duration::from_millis(1_500);

/// Accepts everything and has nothing stored.
fn answer(request: &Request) -> Response {
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/api/v1/auth/oauth2/token") => {
            json(200, value!({"access_token": "t", "expires_in": 300}))
        }
        ("GET", "/api/v1/clients/me/rebac/relationships") => {
            json(200, value!({"relationships": [], "next_cursor": null}))
        }
        ("POST", BATCH_PATH) => StatusCode::NO_CONTENT.into_response(),
        _ => json(404, value!({"detail": "Not Found"})),
    }
}

fn with_pyloros<'a>(url: &'a str, database: &'a str, enabled: &'a str) -> Settings {
    settings(&[
        ("backend", "postgres"),
        ("database_url", database),
        ("connector_secret_key", KEY),
        ("auth_base_url", url),
        ("auth_client_id", "client"),
        ("auth_client_secret", "secret"),
        ("access_sync_enabled", enabled),
    ])
}

/// The relationships written so far, as "object relation subject".
fn written(server: &Server) -> Vec<String> {
    let requests = server.requests().into_iter();
    let batches = requests.filter(|request| request.path == BATCH_PATH);
    let writes = batches.flat_map(|batch| {
        let writes = batch.json()["writes"].take();
        writes.as_array().cloned().unwrap()
    });
    let text = |write: Value| {
        let id = |field: &str| write[field]["id"].as_str().unwrap().to_owned();
        let relation = write["relation"].as_str().unwrap();
        format!("{} {relation} {}", id("object"), id("subject"))
    };
    writes.map(text).collect()
}

async fn wait_for(server: &Server, wanted: &str) {
    let found = async {
        while !written(server).iter().any(|known| known == wanted) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let found = tokio::time::timeout(Duration::from_secs(20), found).await;
    assert!(found.is_ok(), "{wanted} is not in {:?}", written(server));
}

/// Runs `cyberarche access sync` and returns whether it succeeded, and what it printed.
async fn sync(backend: &'static str, database: &str) -> (bool, String) {
    let database = database.to_owned();
    let output = tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_cyberarche"))
            .args(["access", "sync"])
            .current_dir(std::env::temp_dir())
            .env("CYBERARCHE_BACKEND", backend)
            .env("CYBERARCHE_DATABASE_URL", database)
            .output()
            .unwrap()
    });
    let output = output.await.unwrap();
    let printed = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(printed).unwrap())
}

#[tokio::test]
async fn changes_reach_pyloros_through_the_workers() {
    let Some(database) = EmptyDatabase::create().await else {
        return;
    };
    cyberarche_postgres::migrate(&database.url).await.unwrap();
    let service = Service::on(&database).await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let document = alice.document(&workspace, "D").await;
    let server = Server::start(answer).await;
    let settings = with_pyloros(&server.url, &database.url, "true");
    let relay = start_access_relay(&settings, &service.container);
    wait_for(&server, &format!("{} owner alice", id(&workspace))).await;
    wait_for(&server, &format!("{} owner alice", id(&document))).await;
    service.grant(&workspace, "bob", Role::Viewer).await;
    wait_for(&server, &format!("{} viewer bob", id(&workspace))).await;

    // The backfill sends what the graph lacks, which here is all of it.
    let before = written(&server).len();
    let (is_done, printed) = sync("postgres", &database.url).await;
    assert!(is_done && printed.contains("queued 2 objects"), "{printed}");
    assert!(printed.contains("ACCESS_SYNC_ENABLED"), "{printed}");
    let sent_again = async {
        while written(&server).len() < before + 3 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let sent_again = tokio::time::timeout(Duration::from_secs(20), sent_again).await;
    assert!(sent_again.is_ok(), "{:?}", written(&server));
    drop(relay);
    service.container.close().await;
}

/// Task 2.7: without the setting, or without Pyloros, nothing new runs.
#[tokio::test]
async fn the_relay_is_off_unless_it_is_enabled_and_can_work() {
    assert!(!settings(&[]).access_sync);
    let Some(database) = EmptyDatabase::create().await else {
        return;
    };
    cyberarche_postgres::migrate(&database.url).await.unwrap();
    let service = Service::on(&database).await;
    service.alice().workspace("WS").await;
    let server = Server::start(answer).await;
    let without_credentials = Settings {
        auth: Default::default(),
        ..with_pyloros(&server.url, &database.url, "true")
    };
    let in_memory = settings(&[
        ("auth_base_url", &server.url),
        ("auth_client_id", "client"),
        ("auth_client_secret", "secret"),
        ("access_sync_enabled", "true"),
    ]);
    let disabled = with_pyloros(&server.url, &database.url, "false");
    for settings in [disabled, without_credentials, in_memory] {
        let relay = start_access_relay(&settings, &service.container);
        assert!(relay.is_empty());
    }
    tokio::time::sleep(QUIET).await;
    assert!(server.requests().is_empty());
    service.container.close().await;
}

#[tokio::test]
async fn everything_is_queued_only_in_a_database() {
    let (is_done, printed) = sync("memory", "").await;
    assert!(!is_done);
    assert!(printed.contains("postgres backend"), "{printed}");
}

#[test]
fn the_comparison_runs_at_three_in_the_morning() {
    let hours = |now: &str| {
        let now: DateTime<Utc> = now.parse().unwrap();
        until_comparison(now).as_secs_f64() / 3600.0
    };
    assert_eq!(hours("2026-01-01T00:30:00Z"), 2.5);
    assert_eq!(hours("2026-01-01T03:00:00Z"), 24.0);
    assert_eq!(hours("2026-12-31T23:00:00Z"), 4.0);
}
