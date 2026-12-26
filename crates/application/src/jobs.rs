//! The worker loop: takes jobs off the queue and runs their handlers
//! (architecture-quality spec).
//!
//! Handlers check permissions again as the caller who queued the job; being
//! queued grants nothing.

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::queue::{QueuedJob, TaskQueue};
use crate::ports::storage::BlobStorage;
use crate::use_cases::knowledge::{INGEST_JOB, KnowledgeUseCases, SourceFile};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const POLL_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_BACKOFF: Duration = Duration::from_secs(2);

/// Between two attempts of a job without an answer.
const NO_ANSWER_PAUSE: Duration = Duration::from_secs(5);
/// A day at least.
const MAX_ATTEMPTS: u64 = 24 * 60 * 60 / 5;
/// The field of a payload with the attempts so far.
const ATTEMPTS: &str = "attempts";

#[async_trait]
pub trait JobHandler: Send + Sync {
    async fn run(&self, payload: &Value) -> AppResult<()>;
}

pub struct JobRunner {
    queue: Arc<dyn TaskQueue>,
    handlers: HashMap<&'static str, Arc<dyn JobHandler>>,
}

impl JobRunner {
    pub fn new(queue: Arc<dyn TaskQueue>) -> Self {
        Self {
            queue,
            handlers: HashMap::new(),
        }
    }

    pub fn register(&mut self, kind: &'static str, handler: Arc<dyn JobHandler>) {
        self.handlers.insert(kind, handler);
    }

    /// Handles at most one job and tells whether there was one.
    pub async fn run_once(&self, timeout: Duration) -> AppResult<bool> {
        let Some(job) = self.queue.dequeue(timeout).await? else {
            return Ok(false);
        };
        self.dispatch(&job).await;
        Ok(true)
    }

    /// Runs until dropped. A queue failure is logged and retried.
    pub async fn run_forever(&self) {
        loop {
            if let Err(error) = self.run_once(POLL_TIMEOUT).await {
                tracing::error!(%error, "worker loop error; retrying");
                tokio::time::sleep(RETRY_BACKOFF).await;
            }
        }
    }

    async fn dispatch(&self, job: &QueuedJob) {
        let Some(handler) = self.handlers.get(job.kind.as_str()) else {
            tracing::error!(
                job = job.id,
                kind = job.kind,
                "no handler for this job type"
            );
            return;
        };
        let Err(error) = handler.run(&job.payload).await else {
            return;
        };
        let attempts = job.payload[ATTEMPTS].as_u64().unwrap_or(0) + 1;
        if error.is_unavailable() && attempts < MAX_ATTEMPTS {
            return self.run_later(job, attempts).await;
        }
        tracing::error!(job = job.id, kind = job.kind, %error, "job failed");
    }

    /// The caller was told that the job is accepted, so it must outlast a time without
    /// answers about access.
    async fn run_later(&self, job: &QueuedJob, attempts: u64) {
        tracing::warn!(
            job = job.id,
            kind = job.kind,
            attempts,
            "no answer; the job runs later"
        );
        let mut payload = job.payload.clone();
        payload[ATTEMPTS] = attempts.into();
        // Queued before the pause: a worker that stops meanwhile does not lose it.
        if let Err(error) = self.queue.enqueue(&job.kind, payload).await {
            tracing::error!(job = job.id, kind = job.kind, %error, "job failed");
        }
        tokio::time::sleep(NO_ANSWER_PAUSE).await;
    }
}

fn text<'a>(payload: &'a Value, pointer: &str) -> AppResult<&'a str> {
    let missing = || AppError::validation(&format!("job payload has no {pointer}"));
    payload
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(missing)
}

struct IngestFile {
    knowledge: Arc<KnowledgeUseCases>,
    blobs: Arc<dyn BlobStorage>,
}

#[async_trait]
impl JobHandler for IngestFile {
    async fn run(&self, payload: &Value) -> AppResult<()> {
        let caller = CallerContext::new(
            text(payload, "/caller/user_id")?,
            text(payload, "/caller/tenant_id")?,
        );
        let key = text(payload, "/blob_key")?;
        let blob = self
            .blobs
            .get(key)
            .await?
            .ok_or_else(|| AppError::not_found(&format!("blob missing for job: {key}")))?;
        let content_type = payload["content_type"].as_str();
        let file = SourceFile {
            filename: text(payload, "/filename")?.to_owned(),
            content_type: content_type.map_or(blob.content_type, str::to_owned),
            content: blob.content,
        };
        let force = payload["force"].as_bool().unwrap_or(false);
        let workspace = text(payload, "/workspace_id")?.into();
        self.knowledge
            .ingest_file(&caller, &workspace, file, force)
            .await?;
        Ok(())
    }
}

pub fn register_knowledge_jobs(
    runner: &mut JobRunner,
    knowledge: Arc<KnowledgeUseCases>,
    blobs: Arc<dyn BlobStorage>,
) {
    runner.register(INGEST_JOB, Arc::new(IngestFile { knowledge, blobs }));
}
