use crate::RedisClient;
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::queue::{QueuedJob, TaskQueue};
use redis::aio::MultiplexedConnection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::Mutex;
use uuid::Uuid;

const DEFAULT_KEY: &str = "cyberarche:jobs";
/// How much later than asked an idle server may answer.
const GRACE: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
struct StoredJob {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    payload: Value,
}

/// A Redis list: jobs are pushed on the left and taken from the right.
pub struct RedisTaskQueue {
    client: RedisClient,
    key: String,
    /// Waiting for a job blocks its connection, so it has one of its own.
    waiting: Mutex<Option<MultiplexedConnection>>,
}

impl RedisTaskQueue {
    pub fn new(client: RedisClient) -> Self {
        Self::with_key(client, DEFAULT_KEY)
    }

    pub fn with_key(client: RedisClient, key: &str) -> Self {
        Self {
            client,
            key: key.to_owned(),
            waiting: Mutex::default(),
        }
    }

    async fn pop(&self, timeout: Duration) -> AppResult<Option<Vec<u8>>> {
        let mut waiting = self.waiting.lock().await;
        // Taken out while in use, so that a failed connection is not used again.
        let mut connection = match waiting.take() {
            Some(connection) => connection,
            None => self.client.blocking().await?,
        };
        let mut command = redis::cmd("BRPOP");
        command.arg(&self.key).arg(timeout.as_secs_f64());
        let popped = tokio::time::timeout(timeout + GRACE, command.query_async(&mut connection));
        let popped = popped.await.context("Redis did not answer in time")?;
        let popped: Option<(Vec<u8>, Vec<u8>)> = popped.context("cannot take a job")?;
        *waiting = Some(connection);
        Ok(popped.map(|(_key, job)| job))
    }
}

#[async_trait]
impl TaskQueue for RedisTaskQueue {
    async fn enqueue(&self, kind: &str, payload: Value) -> AppResult<String> {
        let job = StoredJob {
            id: Uuid::new_v4().simple().to_string(),
            kind: kind.to_owned(),
            payload,
        };
        let text = serde_json::to_string(&job).context("cannot store the job")?;
        let mut push = redis::cmd("LPUSH");
        push.arg(&self.key).arg(text);
        self.client.run::<()>(&push).await?;
        Ok(job.id)
    }

    async fn dequeue(&self, timeout: Duration) -> AppResult<Option<QueuedJob>> {
        let Some(job) = self.pop(timeout).await? else {
            return Ok(None);
        };
        let job: StoredJob = serde_json::from_slice(&job).context("unreadable job")?;
        Ok(Some(QueuedJob {
            id: job.id,
            kind: job.kind,
            payload: job.payload,
        }))
    }
}
