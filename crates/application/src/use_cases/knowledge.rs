//! Knowledge ingestion and retrieval (rag-knowledge spec).
//!
//! Every workspace has its own RAG project, so tenants are isolated by the RAG
//! service itself.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::queue::TaskQueue;
use crate::ports::rag::{
    IngestionRecord, IngestionRepository, Rag, RagQueryMode, RagTask, RagTaskStatus,
};
use crate::ports::repositories::WorkspaceRepository;
use crate::ports::storage::{Blob, BlobStorage};
use crate::ports::telemetry::Clock;
use crate::use_cases::workspaces::project_slug_for;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::workspaces::Workspace;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub const INGEST_JOB: &str = "knowledge.ingest_file";

pub fn blob_key_for(workspace: &WorkspaceId, content_hash: &str, filename: &str) -> String {
    format!("ingest/{workspace}/{content_hash}/{filename}")
}

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub filename: String,
    pub content: Vec<u8>,
    pub content_type: String,
}

impl SourceFile {
    fn hash(&self) -> String {
        hex::encode(Sha256::digest(&self.content))
    }
}

pub struct KnowledgeUseCases {
    pub workspaces: Arc<dyn WorkspaceRepository>,
    pub ingestions: Arc<dyn IngestionRepository>,
    pub rag: Arc<dyn Rag>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub blobs: Arc<dyn BlobStorage>,
    pub queue: Option<Arc<dyn TaskQueue>>,
}

impl KnowledgeUseCases {
    /// Makes sure the workspace's RAG project exists.
    pub async fn provision_project(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
    ) -> AppResult<Workspace> {
        let workspace = self.workspace(caller, id, Role::Viewer).await?;
        Ok(self.provision(workspace).await?.0)
    }

    /// Uploads a file to the RAG project. Content that was ingested before gives
    /// the existing record, unless `force` is set or that ingestion failed.
    pub async fn ingest_file(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
        file: SourceFile,
        force: bool,
    ) -> AppResult<IngestionRecord> {
        let workspace = self.workspace(caller, id, Role::Editor).await?;
        let (_, slug) = self.provision(workspace).await?;
        let content_hash = file.hash();
        if !force
            && let Some(existing) = self.ingestions.by_hash(id, &content_hash).await?
            && existing.status != RagTaskStatus::Failed
        {
            return Ok(existing);
        }
        self.store_original(id, &content_hash, &file).await?;
        let task = self
            .rag
            .upload(&slug, &file.filename, &file.content, &file.content_type)
            .await?;
        let record = IngestionRecord {
            task_id: task.task_id,
            workspace_id: id.clone(),
            filename: file.filename,
            content_hash,
            status: task.status,
            created_at: self.clock.now(),
            error: None,
        };
        self.ingestions.add(&record).await?;
        Ok(record)
    }

    /// Stores the file and leaves the upload to a worker. Returns the job id.
    pub async fn enqueue_ingestion(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
        file: SourceFile,
        force: bool,
    ) -> AppResult<String> {
        let queue = self
            .queue
            .as_ref()
            .ok_or_else(|| AppError::not_found("ingestion queue is not configured"))?;
        self.workspace(caller, id, Role::Editor).await?;
        let blob_key = self.store_original(id, &file.hash(), &file).await?;
        let payload = json!({
            "caller": {
                "user_id": caller.user_id.as_str(),
                "tenant_id": caller.tenant_id.as_str(),
            },
            "workspace_id": id.as_str(),
            "filename": file.filename,
            "blob_key": blob_key,
            "content_type": file.content_type,
            "force": force,
        });
        queue.enqueue(INGEST_JOB, payload).await
    }

    /// Asks the RAG service for a task's status and stores it.
    pub async fn refresh_task(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
        task_id: &str,
    ) -> AppResult<IngestionRecord> {
        let workspace = self.workspace(caller, id, Role::Viewer).await?;
        let record = self.ingestions.get(id, task_id).await?;
        let (Some(record), Some(slug)) = (record, workspace.rag_project_slug) else {
            return Err(AppError::not_found("ingestion task not found"));
        };
        let task = self.rag.task_status(&slug, task_id).await?;
        self.apply_status(record, task).await
    }

    /// Stores a status reported by the RAG service itself.
    pub async fn complete_from_webhook(&self, task: RagTask) -> AppResult<()> {
        let record = self
            .ingestions
            .by_task_id(&task.task_id)
            .await?
            .ok_or_else(|| AppError::not_found("unknown ingestion task"))?;
        self.apply_status(record, task).await?;
        Ok(())
    }

    /// Searches this workspace's project only.
    pub async fn query(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
        query: &str,
        mode: RagQueryMode,
    ) -> AppResult<String> {
        let workspace = self.workspace(caller, id, Role::Viewer).await?;
        let slug = workspace
            .rag_project_slug
            .ok_or_else(|| AppError::not_found("workspace has no knowledge base yet"))?;
        self.rag.query(&slug, query, mode).await
    }

    pub async fn list_sources(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
    ) -> AppResult<Vec<IngestionRecord>> {
        self.workspace(caller, id, Role::Viewer).await?;
        self.ingestions.list_for_workspace(id).await
    }

    /// Deletes a file from the RAG project along with its stored originals.
    pub async fn delete_source(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
        filename: &str,
    ) -> AppResult<()> {
        let workspace = self.workspace(caller, id, Role::Editor).await?;
        if let Some(slug) = workspace.rag_project_slug {
            self.rag.delete_datasource(&slug, filename).await?;
        }
        for record in self.ingestions.list_for_workspace(id).await? {
            if record.filename == filename {
                let key = blob_key_for(id, &record.content_hash, filename);
                self.blobs.delete(&key).await?;
            }
        }
        self.ingestions.delete_by_filename(id, filename).await
    }

    /// The workspace and the slug of its project.
    async fn provision(&self, workspace: Workspace) -> AppResult<(Workspace, String)> {
        let known = workspace.rag_project_slug.clone();
        let slug = known
            .clone()
            .unwrap_or_else(|| project_slug_for(&workspace));
        self.rag.ensure_project(&slug, &workspace.name).await?;
        if known.is_some() {
            return Ok((workspace, slug));
        }
        let workspace = workspace.with_rag_project(&slug);
        self.workspaces.update(&workspace).await?;
        Ok((workspace, slug))
    }

    async fn store_original(
        &self,
        workspace: &WorkspaceId,
        content_hash: &str,
        file: &SourceFile,
    ) -> AppResult<String> {
        let key = blob_key_for(workspace, content_hash, &file.filename);
        let blob = Blob {
            key: key.clone(),
            content: file.content.clone(),
            content_type: file.content_type.clone(),
        };
        self.blobs.put(blob).await?;
        Ok(key)
    }

    async fn apply_status(
        &self,
        record: IngestionRecord,
        task: RagTask,
    ) -> AppResult<IngestionRecord> {
        if task.status == record.status && task.error == record.error {
            return Ok(record);
        }
        let updated = IngestionRecord {
            status: task.status,
            error: task.error,
            ..record
        };
        self.ingestions.update(&updated).await?;
        Ok(updated)
    }

    async fn workspace(
        &self,
        caller: &CallerContext,
        id: &WorkspaceId,
        role: Role,
    ) -> AppResult<Workspace> {
        let workspace = self
            .workspaces
            .get(&caller.tenant_id, id)
            .await?
            .ok_or_else(|| AppError::not_found("workspace not found"))?;
        self.access.require_workspace(caller, id, role).await?;
        Ok(workspace)
    }
}
