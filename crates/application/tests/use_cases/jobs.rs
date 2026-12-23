use crate::knowledge::file;
use crate::world::*;
use cyberarche_application::jobs::{JobRunner, register_knowledge_jobs};
use cyberarche_application::ports::queue::TaskQueue;
use cyberarche_application::ports::rag::RagTaskStatus;
use cyberarche_application::ports::storage::BlobStorage;
use cyberarche_application::use_cases::knowledge::{INGEST_JOB, blob_key_for};
use cyberarche_application::use_cases::workspaces::project_slug_for;
use cyberarche_domain::memberships::Role;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;

const SOON: Duration = Duration::from_millis(50);

fn runner(world: &World) -> JobRunner {
    let mut runner = JobRunner::new(world.queue.clone());
    register_knowledge_jobs(&mut runner, world.knowledge.clone(), world.blobs.clone());
    runner
}

fn hash(content: &str) -> String {
    hex::encode(Sha256::digest(content))
}

#[tokio::test]
async fn enqueue_does_not_touch_rag_and_worker_completes_it() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let slug = project_slug_for(&workspace);
    let big = file("big.pdf", "%PDF huge");
    world
        .knowledge
        .enqueue_ingestion(&alice(), &workspace.id, big, false)
        .await
        .unwrap();

    assert!(world.rag.files(&slug).unwrap().is_empty());
    assert_eq!(world.queue.pending(), 1);
    let key = blob_key_for(&workspace.id, &hash("%PDF huge"), "big.pdf");
    assert_eq!(
        world.blobs.get(&key).await.unwrap().unwrap().content,
        b"%PDF huge"
    );

    assert!(runner(&world).run_once(SOON).await.unwrap());
    assert_eq!(world.rag.files(&slug).unwrap(), ["big.pdf"]);
    let records = world
        .knowledge
        .list_sources(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].filename, "big.pdf");
    assert_eq!(records[0].status, RagTaskStatus::Processing);
}

#[tokio::test]
async fn enqueue_requires_editor() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let file = file("x.txt", "x");
    let result = world
        .knowledge
        .enqueue_ingestion(&carol(), &workspace.id, file, false)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn failed_job_does_not_kill_the_runner() {
    let world = World::default();
    let missing_blob = json!({
        "caller": {"user_id": "alice", "tenant_id": "acme"},
        "workspace_id": "nope",
        "filename": "x",
        "blob_key": "missing/blob",
    });
    world.queue.enqueue(INGEST_JOB, missing_blob).await.unwrap();
    world.queue.enqueue(INGEST_JOB, json!({})).await.unwrap();
    world.queue.enqueue("unknown", json!({})).await.unwrap();
    let runner = runner(&world);
    for expected in [true, true, true, false] {
        assert_eq!(runner.run_once(SOON).await.unwrap(), expected);
    }
}

#[tokio::test]
async fn a_waiting_worker_gets_a_new_job() {
    let world = World::default();
    let runner = runner(&world);
    let add = async { world.queue.enqueue("unknown", json!({})).await.unwrap() };
    let (handled, _) = tokio::join!(runner.run_once(Duration::from_secs(5)), add);
    assert!(handled.unwrap());
}

#[tokio::test]
async fn delete_source_removes_stored_original() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let notes = file("notes.md", "# notes");
    world
        .knowledge
        .ingest_file(&alice(), &workspace.id, notes, false)
        .await
        .unwrap();
    let key = blob_key_for(&workspace.id, &hash("# notes"), "notes.md");
    assert!(world.blobs.get(&key).await.unwrap().is_some());
    world
        .knowledge
        .delete_source(&alice(), &workspace.id, "notes.md")
        .await
        .unwrap();
    assert!(world.blobs.get(&key).await.unwrap().is_none());
}
