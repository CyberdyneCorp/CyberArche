//! Background jobs, run by workers instead of request handlers
//! (architecture-quality spec).

use crate::error::AppResult;
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct QueuedJob {
    pub id: String,
    pub kind: String,
    pub payload: Value,
}

#[async_trait]
pub trait TaskQueue: Send + Sync {
    /// Adds a job and returns its id.
    async fn enqueue(&self, kind: &str, payload: Value) -> AppResult<String>;
    /// Takes the next job; `None` when none arrives within `timeout`.
    async fn dequeue(&self, timeout: Duration) -> AppResult<Option<QueuedJob>>;
}
