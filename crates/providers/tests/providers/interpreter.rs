use crate::support::{Server, http, json};
use axum::response::IntoResponse;
use cyberarche_application::ports::code_exec::{CodeExecution, CodeExecutionResult, CodeImage};
use cyberarche_providers::{CyberdyneInterpreter, StaticToken};
use serde_json::{Value, json};
use std::sync::Arc;

async fn start(result: Value) -> Server {
    let server = Server::start(move |request| match request.path.as_str() {
        "/sessions" => json(200, json!({"session_id": "s-1"})),
        "/execute" => json(200, result.clone()),
        "/files/s-1/a.png" | "/files/s-1/copy.png" => "same".into_response(),
        "/files/s-1/plots/b%201.svg" => {
            ([("content-type", "image/svg+xml")], "<svg/>").into_response()
        }
        "/files/s-1/empty.png" => "".into_response(),
        _ => json(404, json!({})),
    });
    server.await
}

async fn run(server: &Server) -> CodeExecutionResult {
    let token = Arc::new(StaticToken("svc".into()));
    let interpreter = CyberdyneInterpreter::new(&server.url, http(), token).unwrap();
    interpreter.run("plot()").await.unwrap()
}

#[tokio::test]
async fn runs_code_and_collects_figures_and_tables() {
    let result = json!({
        "success": true,
        "stdout": "out",
        "stderr": null,
        "result": 42,
        "rich_outputs": [
            {"mime_type": "image/png", "artifact": "a.png"},
            {"mime_type": "text/html", "text": "<table/>"},
            {"mime_type": "application/json", "text": "{}"},
            {"mime_type": "text/plain", "text": ""},
        ],
        "artifacts": [
            "a.png",
            {"name": "copy.png"},
            {"name": "plots/b 1.svg"},
            {"name": "empty.png"},
            {"name": "gone.png"},
            {"name": "data.csv"},
        ],
    });
    let server = start(result).await;
    let image = |filename: &str, content: &str, content_type: &str| CodeImage {
        filename: filename.into(),
        content: content.into(),
        content_type: content_type.into(),
    };
    let expected = CodeExecutionResult {
        success: true,
        stdout: "out".into(),
        result: Some("42".into()),
        images: vec![
            image("a.png", "same", "text/plain; charset=utf-8"),
            image("plots/b 1.svg", "<svg/>", "image/svg+xml"),
        ],
        tables: vec!["<table/>".into(), "{}".into()],
        ..CodeExecutionResult::default()
    };
    assert_eq!(run(&server).await, expected);
    let requests = server.requests();
    let sent = json!({"code": "plot()", "session_id": "s-1", "restricted": true});
    assert_eq!(requests[1].json(), sent);
    assert!(
        requests
            .iter()
            .all(|request| request.header("authorization") == "Bearer svc")
    );
}

#[tokio::test]
async fn errors_in_the_code_are_part_of_the_result() {
    let server = start(json!({"success": false, "stderr": "tb", "error": "NameError"})).await;
    let expected = CodeExecutionResult {
        stderr: "tb".into(),
        error: Some("NameError".into()),
        ..CodeExecutionResult::default()
    };
    assert_eq!(run(&server).await, expected);
}
