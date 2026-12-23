//! CyberdyneRAG behind a provider seam (rag-knowledge spec).

use crate::error::{AppError, AppResult};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::WorkspaceId;
use std::str::FromStr;

/// An enum stored and sent as lowercase text.
macro_rules! text_enum {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }

        impl FromStr for $name {
            type Err = AppError;

            fn from_str(text: &str) -> AppResult<Self> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(AppError::validation(&format!(
                        concat!("'{}' is not a valid ", stringify!($name)),
                        text
                    ))),
                }
            }
        }
    };
}

text_enum!(RagQueryMode {
    Local = "local",
    Global = "global",
    Hybrid = "hybrid",
    Naive = "naive",
    Mix = "mix",
});

text_enum!(RagTaskStatus {
    Pending = "pending",
    Converting = "converting",
    Processing = "processing",
    Completed = "completed",
    Failed = "failed",
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RagTask {
    pub task_id: String,
    pub status: RagTaskStatus,
    pub error: Option<String>,
}

/// Every project, named by its slug, is isolated from the others.
#[async_trait]
pub trait Rag: Send + Sync {
    async fn ensure_project(&self, slug: &str, name: &str) -> AppResult<()>;
    async fn upload(
        &self,
        slug: &str,
        filename: &str,
        content: &[u8],
        content_type: &str,
    ) -> AppResult<RagTask>;
    async fn task_status(&self, slug: &str, task_id: &str) -> AppResult<RagTask>;
    async fn query(&self, slug: &str, query: &str, mode: RagQueryMode) -> AppResult<String>;
    async fn delete_datasource(&self, slug: &str, filename: &str) -> AppResult<()>;
}

/// Links a RAG task to a file of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestionRecord {
    pub task_id: String,
    pub workspace_id: WorkspaceId,
    pub filename: String,
    pub content_hash: String,
    pub status: RagTaskStatus,
    pub created_at: DateTime<Utc>,
    pub error: Option<String>,
}

#[async_trait]
pub trait IngestionRepository: Send + Sync {
    async fn add(&self, record: &IngestionRecord) -> AppResult<()>;
    async fn get(
        &self,
        workspace: &WorkspaceId,
        task_id: &str,
    ) -> AppResult<Option<IngestionRecord>>;
    async fn by_hash(
        &self,
        workspace: &WorkspaceId,
        content_hash: &str,
    ) -> AppResult<Option<IngestionRecord>>;
    async fn by_task_id(&self, task_id: &str) -> AppResult<Option<IngestionRecord>>;
    async fn list_for_workspace(&self, workspace: &WorkspaceId) -> AppResult<Vec<IngestionRecord>>;
    async fn update(&self, record: &IngestionRecord) -> AppResult<()>;
    async fn delete_by_filename(&self, workspace: &WorkspaceId, filename: &str) -> AppResult<()>;
}
