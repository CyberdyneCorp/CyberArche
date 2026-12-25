//! `cyberarche access setup` against a server that stands in for Pyloros
//! (relationship-permissions spec).

use crate::upstream::{Request, Server, json};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json as value};
use std::process::Command;
use std::sync::{Arc, Mutex};

const TOKEN_PATH: &str = "/api/v1/auth/oauth2/token";
const MODEL_PATH: &str = "/api/v1/clients/me/rebac/model";
const ALL_SCOPES: &str = "directory:read rebac:check rebac:manage rebac:read";

type Model = Arc<Mutex<Option<Value>>>;

fn answer(request: &Request, scopes: &str, model: &Model) -> Response {
    let refuse = |status: u16, title: &str| {
        json(
            status,
            value!({"title": title, "detail": title, "status": status}),
        )
    };
    let may = |scope: &str| scopes.split(' ').any(|granted| granted == scope);
    let mut model = model.lock().unwrap();
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", TOKEN_PATH) => json(
            200,
            value!({"access_token": "t", "expires_in": 300, "scope": scopes}),
        ),
        ("PUT", MODEL_PATH) if may("rebac:manage") => {
            *model = Some(request.json());
            StatusCode::NO_CONTENT.into_response()
        }
        ("GET", MODEL_PATH) if may("rebac:read") => match &*model {
            Some(model) => json(200, model.clone()),
            None => refuse(404, "No relationship model installed"),
        },
        (_, MODEL_PATH) => refuse(403, "Insufficient scope"),
        _ => refuse(404, "Not Found"),
    }
}

struct Pyloros {
    server: Server,
    model: Model,
}

impl Pyloros {
    async fn start(scopes: &'static str) -> Self {
        let model = Model::default();
        let stored = model.clone();
        let server = Server::start(move |request| answer(request, scopes, &stored)).await;
        Self { server, model }
    }

    /// Runs the command and returns whether it succeeded, and what it printed.
    async fn setup(&self, arguments: &'static [&str]) -> (bool, String) {
        run(self.server.url.clone(), "secret", arguments).await
    }

    fn installed(&self) -> Option<Value> {
        self.model.lock().unwrap().clone()
    }
}

async fn run(url: String, secret: &'static str, arguments: &'static [&str]) -> (bool, String) {
    let output = tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_cyberarche"))
            .args(["access", "setup"])
            .args(arguments)
            .current_dir(std::env::temp_dir())
            .env("CYBERARCHE_AUTH_BASE_URL", url)
            .env("CYBERARCHE_AUTH_CLIENT_ID", "client")
            .env("CYBERARCHE_AUTH_CLIENT_SECRET", secret)
            .output()
            .unwrap()
    });
    let output = output.await.unwrap();
    let printed = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8(printed).unwrap())
}

#[tokio::test]
async fn the_model_is_installed_and_then_passes_the_check() {
    let pyloros = Pyloros::start(ALL_SCOPES).await;
    let (is_ready, printed) = pyloros.setup(&["--check"]).await;
    assert!(!is_ready);
    assert!(
        printed.contains("no relationship model is installed"),
        "{printed}"
    );
    assert_eq!(pyloros.installed(), None);

    let (is_ready, printed) = pyloros.setup(&[]).await;
    assert!(is_ready, "{printed}");
    let types = &pyloros.installed().unwrap()["types"];
    assert_eq!(types.as_object().unwrap().len(), 4);
    let (is_ready, printed) = pyloros.setup(&["--check"]).await;
    assert!(is_ready, "{printed}");
}

#[tokio::test]
async fn the_check_reports_a_different_model_and_changes_nothing() {
    let pyloros = Pyloros::start(ALL_SCOPES).await;
    assert!(pyloros.setup(&[]).await.0);
    let mut changed = pyloros.installed().unwrap();
    changed["types"]["folder"]["permissions"]["read"] = value!([{"relation": "owner"}]);
    *pyloros.model.lock().unwrap() = Some(changed.clone());
    let (is_ready, printed) = pyloros.setup(&["--check"]).await;
    assert!(!is_ready);
    assert!(
        printed.contains("folder: permission read is different"),
        "{printed}"
    );
    assert_eq!(pyloros.installed(), Some(changed));
}

#[tokio::test]
async fn a_missing_permission_is_named() {
    let pyloros = Pyloros::start("directory:read rebac:read").await;
    let (is_ready, printed) = pyloros.setup(&["--check"]).await;
    assert!(!is_ready);
    for scope in ["rebac:manage", "rebac:check"] {
        assert!(printed.contains(scope), "{printed}");
    }
    assert!(!printed.contains("rebac:read"), "{printed}");
    let (is_ready, _) = pyloros.setup(&[]).await;
    assert!(!is_ready);
}

#[tokio::test]
async fn a_service_without_relationships_is_reported() {
    let server = Server::start(|request| match request.path.as_str() {
        TOKEN_PATH => json(200, value!({"access_token": "t", "expires_in": 300})),
        _ => json(404, value!({"detail": "Not Found"})),
    });
    let (is_ready, printed) = run(server.await.url, "secret", &["--check"]).await;
    assert!(!is_ready);
    assert!(
        printed.contains("does not support relationships"),
        "{printed}"
    );
}

#[tokio::test]
async fn credentials_are_required() {
    let (is_ready, printed) = run("http://127.0.0.1:1".into(), "", &["--check"]).await;
    assert!(!is_ready);
    assert!(printed.contains("auth_client_secret"), "{printed}");
}
