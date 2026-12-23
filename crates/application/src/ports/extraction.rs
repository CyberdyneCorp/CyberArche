//! Uploaded files to document content (ai-agent spec).

use crate::error::AppResult;
use async_trait::async_trait;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedTable {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Unsupported and unreadable files fail with `ValidationFailed`.
#[async_trait]
pub trait FileExtractor: Send + Sync {
    /// Sheets become `table` blocks and text becomes paragraphs and headings.
    async fn extract_blocks(&self, filename: &str, content: Vec<u8>) -> AppResult<Vec<Value>>;
    /// A CSV or Excel sheet, with its first row as the header.
    async fn extract_table(&self, filename: &str, content: Vec<u8>) -> AppResult<ExtractedTable>;
}
