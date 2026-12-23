//! Starting and stopping the roles.

use crate::support::{Client, Service, id, serve_api, settings, with_tokens};
use chrono::{TimeDelta, Utc};
use cyberarche_application::AppError;
use cyberarche_server::{Container, repeat, serve, start_schedulers};
use reqwest::Method;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(10);

#[tokio::test]
async fn scheduler_loop_survives_a_failing_tick() {
    let calls = AtomicUsize::new(0);
    let (sender, mut done) = tokio::sync::mpsc::channel(1);
    let tick = || async {
        match calls.fetch_add(1, Ordering::SeqCst) {
            0 => Err(AppError::validation("boom")),
            1 => panic!("worse"),
            _ => {
                let _ = sender.try_send(());
                Ok(1)
            }
        }
    };
    tokio::select! {
        () = repeat("test", Duration::ZERO, tick) => {}
        done = timeout(PATIENCE, done.recv()) => assert_eq!(done.unwrap(), Some(())),
    }
    assert!(calls.into_inner() >= 3);
}

/// Schedules a task that is due and tells whether the schedulers run it.
async fn runs_due_task(changes: &[(&str, &str)], limit: Duration) -> bool {
    let service = Service::start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let path = format!("/workspaces/{}/agent/tasks", id(&workspace));
    let new = json!({"name": "T", "instruction": "x", "schedule_cron": "0 9 * * *"});
    let task = alice.create(&path, new).await;
    let tasks = &service.container.repositories.scheduled_agents;
    let task_id = id(&task).into();
    let mut stored = tasks.get(&"acme".into(), &task_id).await.unwrap().unwrap();
    stored.next_run_at = Some(Utc::now() - TimeDelta::minutes(1));
    tasks.update(&stored).await.unwrap();

    let running = start_schedulers(&settings(changes), &service.container.cases);
    let runs = format!("{path}/{}/runs", id(&task));
    let ran = timeout(limit, async {
        while alice.read(&runs).await == json!([]) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let ran = ran.await.is_ok();
    drop(running);
    ran
}

#[tokio::test]
async fn postgres_deployment_ticks_the_scheduler() {
    let changes = [("backend", "postgres"), ("scheduler_interval_seconds", "0")];
    assert!(runs_due_task(&changes, PATIENCE).await);
}

#[tokio::test]
async fn scheduler_not_started_when_disabled_or_on_memory_backend() {
    let now = ("scheduler_interval_seconds", "0");
    let disabled = [("backend", "postgres"), ("enable_scheduler", "false"), now];
    let in_memory = [("backend", "memory"), ("enable_scheduler", "true"), now];
    let limit = Duration::from_millis(200);
    assert!(!runs_due_task(&disabled, limit).await);
    assert!(!runs_due_task(&in_memory, limit).await);
}

/// The program, on a port of its own.
struct Program {
    child: Child,
    url: String,
}

impl Program {
    fn start(role: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cyberarche"))
            .arg(role)
            .current_dir(std::env::temp_dir())
            .env("CYBERARCHE_API_HOST", "127.0.0.1")
            .env("CYBERARCHE_API_PORT", "0")
            .env("CYBERARCHE_MCP_HOST", "127.0.0.1")
            .env("CYBERARCHE_MCP_PORT", "0")
            .env("CYBERARCHE_BACKEND", "memory")
            .env("RUST_LOG", "info")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut log = BufReader::new(child.stderr.take().unwrap()).lines();
        let url = log.find_map(|line| {
            let line = line.unwrap();
            let (_, address) = line.split_once("listening on ")?;
            Some(format!("http://{address}"))
        });
        // Keeps reading, so that the program can keep writing.
        std::thread::spawn(move || log.for_each(drop));
        Self {
            child,
            url: url.unwrap(),
        }
    }

    fn is_healthy(path: &str) -> bool {
        let mut check = Command::new(env!("CARGO_BIN_EXE_cyberarche"));
        let check = check.args(["health", path]).stderr(Stdio::null());
        check.status().unwrap().success()
    }

    /// Asks it to stop and tells whether it ended well.
    fn stop(mut self) -> bool {
        let id = self.child.id().to_string();
        let kill = Command::new("kill").args(["-TERM", &id]).status();
        assert!(kill.unwrap().success());
        self.child.wait().unwrap().success()
    }
}

#[test]
fn owned_container_is_closed_on_shutdown() {
    for (role, health) in [("api", "/api/v1/health"), ("mcp", "/health")] {
        let program = Program::start(role);
        assert!(Program::is_healthy(&format!("{}{health}", program.url)));
        assert!(!Program::is_healthy(&format!("{}/nope", program.url)));
        assert!(program.stop(), "{role}");
    }
}

#[tokio::test]
async fn shared_container_survives_app_shutdown() {
    let service = Service::start().await;
    let app = cyberarche_server::api(&service.settings, &service.container).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(serve(listener, app, async {
        let _ = stopped.await;
    }));
    let client = Client::new(&url).bearer("alice-token");
    client.workspace("WS").await;
    drop(client);
    stop.send(()).unwrap();
    let served = timeout(PATIENCE, serving).await;
    served.unwrap().unwrap().unwrap();

    let workspaces = service.alice().read("/workspaces").await;
    assert_eq!(workspaces[0]["name"], "WS");
}

#[tokio::test]
async fn cors_preflight_allows_configured_origin() {
    let settings = settings(&[("cors_origins", r#"["http://app.test"]"#)]);
    let container = Container::build(&settings, with_tokens()).await.unwrap();
    let client = Client::new(&serve_api(&settings, &container).await)
        .header("origin", "http://app.test")
        .header("access-control-request-method", "GET");
    let reply = client.send(Method::OPTIONS, "/workspaces", None).await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("access-control-allow-origin"),
        "http://app.test"
    );
    assert_eq!(reply.header("access-control-allow-credentials"), "true");
}
