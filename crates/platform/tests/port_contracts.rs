//! One behaviour for the in-memory and the real adapter of each port.
#![allow(clippy::unwrap_used)]

mod support;

use cyberarche_application::memory::{MemoryBlobs, MemoryQueue};
use cyberarche_application::ports::queue::TaskQueue;
use cyberarche_application::ports::storage::{Blob, BlobStorage};
use cyberarche_platform::{FileBlobs, RedisTaskQueue};
use serde_json::json;
use std::time::Duration;

fn blob(key: &str, content: &[u8], content_type: &str) -> Blob {
    Blob {
        key: key.into(),
        content: content.into(),
        content_type: content_type.into(),
    }
}

async fn check_blobs(blobs: &dyn BlobStorage) {
    let key = "ingest/ws/hash/report final.pdf";
    let first = blob(key, b"content", "text/plain");
    blobs.put(first.clone()).await.unwrap();
    assert_eq!(blobs.get(key).await.unwrap(), Some(first));
    let second = blob(key, b"%PDF", "application/pdf");
    blobs.put(second.clone()).await.unwrap();
    assert_eq!(blobs.get(key).await.unwrap(), Some(second));
    assert_eq!(blobs.get("missing").await.unwrap(), None);
    for _ in 0..2 {
        blobs.delete(key).await.unwrap();
        assert_eq!(blobs.get(key).await.unwrap(), None);
    }
}

#[tokio::test]
async fn blob_storage_contract() {
    check_blobs(&MemoryBlobs::default()).await;
}

#[tokio::test]
async fn filesystem_blob_adapter_passes_the_same_contract() {
    let directory = tempfile::tempdir().unwrap();
    check_blobs(&FileBlobs::new(directory.path().join("new/blobs")).unwrap()).await;
}

/// The layout of the Python service.
#[tokio::test]
async fn existing_blob_files_stay_readable() {
    let directory = tempfile::tempdir().unwrap();
    let blobs = FileBlobs::new(directory.path()).unwrap();
    // The SHA-256 of "a/b".
    let digest = "c14cddc033f64b9dea80ea675cf280a015e672516090a5626781153dc68fea11";
    let folder = directory.path().join("c1");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join(format!("{digest}.bin")), b"old").unwrap();
    let found = blobs.get("a/b").await.unwrap();
    assert_eq!(found, Some(blob("a/b", b"old", "application/octet-stream")));

    let meta = folder.join(format!("{digest}.meta.json"));
    std::fs::write(&meta, r#"{"key": "a/b", "content_type": "image/png"}"#).unwrap();
    let found = blobs.get("a/b").await.unwrap();
    assert_eq!(found, Some(blob("a/b", b"old", "image/png")));

    blobs.delete("a/b").await.unwrap();
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
}

async fn check_queue(queue: &dyn TaskQueue) {
    let id = queue.enqueue("test.job", json!({"n": 1})).await.unwrap();
    let job = queue
        .dequeue(Duration::from_millis(500))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((job.id, job.kind.as_str()), (id, "test.job"));
    assert_eq!(job.payload, json!({"n": 1}));
    let idle = queue.dequeue(Duration::from_millis(50)).await.unwrap();
    assert_eq!(idle, None);
}

#[tokio::test]
async fn task_queue_contract() {
    check_queue(&MemoryQueue::default()).await;
    if let Some(redis) = support::redis() {
        check_queue(&RedisTaskQueue::with_key(redis, &support::unique("jobs"))).await;
    }
}
