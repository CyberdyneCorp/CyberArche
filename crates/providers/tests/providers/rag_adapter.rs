//! What the RAG adapter sends and how it reads the answers.

use crate::support::{Server, http, json};
use axum::http::Method;
use cyberarche_application::ports::rag::{Rag, RagQueryMode, RagTaskStatus};
use cyberarche_domain::DomainError;
use cyberarche_providers::{CyberdyneRag, StaticToken};
use serde_json::json;
use std::sync::Arc;

fn adapter(server: &Server) -> CyberdyneRag {
    let token = Arc::new(StaticToken("rag-token".into()));
    CyberdyneRag::new(&server.url, http(), token).unwrap()
}

fn methods(server: &Server) -> Vec<Method> {
    let requests = server.requests().into_iter();
    requests.map(|request| request.method).collect()
}

#[tokio::test]
async fn ensure_project_skips_creation_when_it_exists() {
    let server = Server::json(200, json!({"slug": "ws-1"})).await;
    adapter(&server)
        .ensure_project("ws-1", "One")
        .await
        .unwrap();
    let request = server.request();
    assert_eq!(
        (request.method, &*request.path),
        (Method::GET, "/api/v1/projects/ws-1")
    );
    assert_eq!(request.headers["authorization"], "Bearer rag-token");
}

#[tokio::test]
async fn ensure_project_creates_when_missing() {
    // 409: another request was faster.
    for status in [201, 409] {
        let server = Server::start(move |request| match request.method {
            Method::GET => json(404, json!({})),
            _ => json(status, json!({})),
        });
        let server = server.await;
        adapter(&server)
            .ensure_project("ws-1", "One")
            .await
            .unwrap();
        assert_eq!(methods(&server), [Method::GET, Method::POST]);
        let creation = &server.requests()[1];
        assert_eq!(creation.path, "/api/v1/projects/");
        assert_eq!(creation.json(), json!({"slug": "ws-1", "name": "One"}));
    }
}

#[tokio::test]
async fn failing_to_create_a_project_is_a_conflict() {
    let server = Server::json(500, json!({})).await;
    let error = adapter(&server)
        .ensure_project("ws-1", "One")
        .await
        .unwrap_err();
    assert!(matches!(error.domain(), Some(DomainError::Conflict(_))));
}

#[tokio::test]
async fn upload_returns_task_and_poll_maps_status() {
    let server = Server::start(|request| match request.path.as_str() {
        "/api/v1/projects/ws-1/documents/upload" => {
            json(200, json!({"status": "processing", "task_id": "t-9"}))
        }
        "/api/v1/projects/ws-1/tasks/t-9" => {
            json(200, json!({"status": "completed", "error_message": null}))
        }
        _ => json(404, json!({})),
    });
    let server = server.await;
    let adapter = adapter(&server);
    let task = adapter.upload("ws-1", "relatório \"1\".pdf", b"%PDF", "application/pdf");
    let task = task.await.unwrap();
    assert_eq!(
        (&*task.task_id, task.status),
        ("t-9", RagTaskStatus::Processing)
    );
    let upload = String::from_utf8(server.request().body.to_vec()).unwrap();
    // The name as it is, which is how the file is found again.
    assert!(
        upload.contains(r#"name="files"; filename="relatório \"1\".pdf""#),
        "{upload}"
    );
    assert!(
        upload.contains("application/pdf\r\n\r\n%PDF\r\n"),
        "{upload}"
    );

    let polled = adapter.task_status("ws-1", "t-9").await.unwrap();
    assert_eq!(
        (polled.status, polled.error),
        (RagTaskStatus::Completed, None)
    );
    let missing = adapter.task_status("ws-1", "gone").await.unwrap_err();
    assert!(matches!(missing.domain(), Some(DomainError::NotFound(_))));
}

#[tokio::test]
async fn query_sends_mode_and_returns_result() {
    let server = Server::json(200, json!({"result": "an answer"})).await;
    let query = adapter(&server)
        .query("ws-1", "what is arche?", RagQueryMode::Hybrid)
        .await;
    assert_eq!(query.unwrap(), "an answer");
    let request = server.request();
    assert_eq!(request.path, "/api/v1/projects/ws-1/queries/sync");
    assert_eq!(
        (&*request.query["mode"], &*request.query["query"]),
        ("hybrid", "what is arche?")
    );
}

#[tokio::test]
async fn query_reads_the_older_answer_format() {
    let server = Server::json(200, json!({"result": "", "response": "older"})).await;
    let query = adapter(&server).query("ws-1", "q", RagQueryMode::Mix).await;
    assert_eq!(query.unwrap(), "older");
}

/// Python put the name into the URL as it was, so that `?`, `#` and `/` led to
/// another address and the file stayed in the knowledge base.
#[tokio::test]
async fn delete_datasource_finds_files_with_special_characters() {
    let server = Server::json(204, json!(null)).await;
    let name = "a/b? c#1.pdf";
    adapter(&server)
        .delete_datasource("ws-1", name)
        .await
        .unwrap();
    let request = server.request();
    assert_eq!(request.method, Method::DELETE);
    assert_eq!(
        request.path,
        "/api/v1/projects/ws-1/datasources/a%2Fb%3F%20c%231.pdf"
    );
}

#[tokio::test]
async fn deleting_a_missing_datasource_succeeds() {
    let server = Server::json(404, json!({})).await;
    adapter(&server)
        .delete_datasource("ws-1", "x")
        .await
        .unwrap();
    let server = Server::json(500, json!({})).await;
    let failed = adapter(&server).delete_datasource("ws-1", "x").await;
    assert_eq!(failed.unwrap_err().upstream_status(), Some(500));
}
