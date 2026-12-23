//! Against the real CyberdyneRAG, in projects that are deleted afterwards.
//! Skipped without the variables of `integration_live` and
//! `CYBERARCHE_IT_RAG_URL`.

use crate::integration_live::{live, sign_in};
use crate::support::{Client, Service, id};
use cyberarche_application::ports::rag::{RagQueryMode, RagTaskStatus};
use cyberarche_server::Overrides;
use futures_util::FutureExt;
use serde_json::json;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::time::{Duration, Instant};
use uuid::Uuid;

const PATIENCE: Duration = Duration::from_secs(90);
const CONTENT: &[u8] = b"CyberArche is an AI-centric collaborative document platform. \
    Its whiteboard block is Excalidraw-style and supports mind maps.";

fn is_final(status: &str) -> bool {
    ["completed", "failed"].contains(&status)
}

struct Live {
    service: Service,
    token: String,
    rag_url: String,
}

async fn start() -> Option<Live> {
    let rag_url = live("RAG_URL")?;
    let (auth, token) = sign_in().await?;
    let changes = [
        ("auth_base_url", auth.as_str()),
        ("rag_base_url", rag_url.as_str()),
        ("rag_api_token", token.as_str()),
    ];
    let service = Service::with(&changes, Overrides::default()).await;
    Some(Live {
        service,
        token,
        rag_url,
    })
}

impl Live {
    /// Deletes the project whether or not the test succeeds.
    async fn with_project(&self, slug: &str, test: impl Future<Output = ()>) {
        let result = AssertUnwindSafe(test).catch_unwind().await;
        let rag = Client::new(self.rag_url.trim_end_matches('/')).bearer(&self.token);
        rag.delete(&format!("/projects/{slug}?hard_delete=true"))
            .await;
        if let Err(panic) = result {
            resume_unwind(panic);
        }
    }
}

#[tokio::test]
async fn live_rag_full_lifecycle() {
    let Some(live) = start().await else {
        return;
    };
    let rag = &live.service.container.services.rag;
    let slug = format!("cyberarche-it-{}", Uuid::new_v4().simple());
    live.with_project(&slug, async {
        rag.ensure_project(&slug, "CyberArche IT").await.unwrap();
        rag.ensure_project(&slug, "CyberArche IT").await.unwrap();
        let mut task = rag
            .upload(&slug, "facts.txt", CONTENT, "text/plain")
            .await
            .unwrap();
        let started = Instant::now();
        while !is_final(task.status.as_str()) && started.elapsed() < PATIENCE {
            tokio::time::sleep(Duration::from_secs(3)).await;
            task = rag.task_status(&slug, &task.task_id).await.unwrap();
        }
        assert_eq!(task.status, RagTaskStatus::Completed);

        let question = "What style is CyberArche's whiteboard block?";
        let answer = rag.query(&slug, question, RagQueryMode::Hybrid).await;
        assert!(answer.unwrap().to_lowercase().contains("excalidraw"));
        rag.delete_datasource(&slug, "facts.txt").await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn live_knowledge_use_case_flow_against_real_rag() {
    let Some(live) = start().await else {
        return;
    };
    let user = live.service.anonymous().bearer(&live.token);
    let workspace = user.workspace("Live RAG WS").await;
    let slug = workspace["rag_project_slug"].as_str().unwrap();
    let base = format!("/workspaces/{}/knowledge", id(&workspace));
    let files = format!("{base}/files");
    live.with_project(slug, async {
        let uploaded = user
            .upload(&files, "facts.txt", CONTENT, "text/plain")
            .await;
        let task = uploaded.json()["task_id"].as_str().unwrap().to_owned();
        let status = format!("{base}/tasks/{task}");
        let started = Instant::now();
        let mut record = uploaded.json();
        while !is_final(record["status"].as_str().unwrap()) && started.elapsed() < PATIENCE {
            tokio::time::sleep(Duration::from_secs(3)).await;
            record = user.read(&status).await;
        }
        assert_eq!(record["status"], "completed");

        let question = json!({"query": "What kind of platform is CyberArche?"});
        let answer = user.post(&format!("{base}/query"), question).await.json();
        assert!(answer.to_string().to_lowercase().contains("cyberarche"));
        let deleted = user.delete(&format!("{files}/facts.txt")).await;
        assert_eq!(deleted.status, 204);
        assert_eq!(user.read(&files).await, json!([]));
    })
    .await;
}
