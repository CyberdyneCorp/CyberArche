//! Sandboxed Python execution (code-execution spec).

use crate::error::AppResult;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeImage {
    pub filename: String,
    pub content: Vec<u8>,
    pub content_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CodeExecutionResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub result: Option<String>,
    pub error: Option<String>,
    pub images: Vec<CodeImage>,
    /// Text, HTML or JSON outputs.
    pub tables: Vec<String>,
}

#[async_trait]
pub trait CodeExecution: Send + Sync {
    /// Errors in the code are part of the result; only infrastructure failures
    /// are returned as errors.
    async fn run(&self, code: &str) -> AppResult<CodeExecutionResult>;
}
