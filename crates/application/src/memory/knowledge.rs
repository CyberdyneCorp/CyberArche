use super::table::Table;
use crate::error::{AppError, AppResult};
use crate::ports::queue::{QueuedJob, TaskQueue};
use crate::ports::rag::{
    IngestionRecord, IngestionRepository, Rag, RagQueryMode, RagTask, RagTaskStatus,
};
use async_trait::async_trait;
use cyberarche_domain::ids::WorkspaceId;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Debug, Default)]
struct Project {
    files: BTreeSet<String>,
    tasks: HashMap<String, RagTask>,
}

#[derive(Debug, Default)]
struct Projects {
    last_task: usize,
    by_slug: HashMap<String, Project>,
}

/// Uploads start out processing and complete at the next status check.
#[derive(Debug, Default)]
pub struct MemoryRag {
    projects: Mutex<Projects>,
    down: AtomicBool,
}

impl MemoryRag {
    /// Makes provisioning fail, as in a provider outage.
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::Relaxed);
    }

    /// The files of a project; `None` when it does not exist.
    pub fn files(&self, slug: &str) -> Option<Vec<String>> {
        let projects = self.projects.lock();
        let project = projects.by_slug.get(slug)?;
        Some(project.files.iter().cloned().collect())
    }

    pub fn task_count(&self, slug: &str) -> usize {
        let projects = self.projects.lock();
        projects.by_slug.get(slug).map_or(0, |p| p.tasks.len())
    }
}

#[async_trait]
impl Rag for MemoryRag {
    async fn ensure_project(&self, slug: &str, _name: &str) -> AppResult<()> {
        if self.down.load(Ordering::Relaxed) {
            return Err(anyhow::anyhow!("RAG provider down").into());
        }
        let mut projects = self.projects.lock();
        projects.by_slug.entry(slug.to_owned()).or_default();
        Ok(())
    }

    async fn upload(
        &self,
        slug: &str,
        filename: &str,
        _content: &[u8],
        _content_type: &str,
    ) -> AppResult<RagTask> {
        let mut projects = self.projects.lock();
        projects.last_task += 1;
        let task = RagTask {
            task_id: format!("task-{:04}", projects.last_task),
            status: RagTaskStatus::Processing,
            error: None,
        };
        let project = projects.by_slug.entry(slug.to_owned()).or_default();
        project.files.insert(filename.to_owned());
        project.tasks.insert(task.task_id.clone(), task.clone());
        Ok(task)
    }

    async fn task_status(&self, slug: &str, task_id: &str) -> AppResult<RagTask> {
        let mut projects = self.projects.lock();
        let task = projects
            .by_slug
            .get_mut(slug)
            .and_then(|project| project.tasks.get_mut(task_id))
            .ok_or_else(|| AppError::not_found("RAG task not found"))?;
        if task.status == RagTaskStatus::Processing {
            task.status = RagTaskStatus::Completed;
        }
        Ok(task.clone())
    }

    async fn query(&self, slug: &str, query: &str, mode: RagQueryMode) -> AppResult<String> {
        let sources = self.files(slug).unwrap_or_default().join(", ");
        Ok(format!(
            "[{slug}:{}] {query} -> sources: {sources}",
            mode.as_str()
        ))
    }

    async fn delete_datasource(&self, slug: &str, filename: &str) -> AppResult<()> {
        if let Some(project) = self.projects.lock().by_slug.get_mut(slug) {
            project.files.remove(filename);
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryIngestions(Table<String, IngestionRecord>);

#[async_trait]
impl IngestionRepository for MemoryIngestions {
    async fn add(&self, record: &IngestionRecord) -> AppResult<()> {
        self.update(record).await
    }

    async fn get(
        &self,
        workspace: &WorkspaceId,
        task_id: &str,
    ) -> AppResult<Option<IngestionRecord>> {
        let found = self.by_task_id(task_id).await?;
        Ok(found.filter(|record| record.workspace_id == *workspace))
    }

    async fn by_hash(
        &self,
        workspace: &WorkspaceId,
        content_hash: &str,
    ) -> AppResult<Option<IngestionRecord>> {
        let mut records = self.list_for_workspace(workspace).await?;
        records.retain(|record| record.content_hash == content_hash);
        Ok(records.into_iter().next())
    }

    async fn by_task_id(&self, task_id: &str) -> AppResult<Option<IngestionRecord>> {
        Ok(self.0.get(&task_id.to_owned()))
    }

    async fn list_for_workspace(&self, workspace: &WorkspaceId) -> AppResult<Vec<IngestionRecord>> {
        Ok(self.0.select(|record| record.workspace_id == *workspace))
    }

    async fn update(&self, record: &IngestionRecord) -> AppResult<()> {
        self.0.put(record.task_id.clone(), record.clone());
        Ok(())
    }

    async fn delete_by_filename(&self, workspace: &WorkspaceId, filename: &str) -> AppResult<()> {
        self.0
            .retain(|record| record.workspace_id != *workspace || record.filename != filename);
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Jobs {
    last_id: usize,
    pending: VecDeque<QueuedJob>,
}

/// A queue within one process.
#[derive(Debug, Default)]
pub struct MemoryQueue {
    jobs: Mutex<Jobs>,
    added: Notify,
}

impl MemoryQueue {
    pub fn pending(&self) -> usize {
        self.jobs.lock().pending.len()
    }

    async fn next(&self) -> QueuedJob {
        loop {
            if let Some(job) = self.jobs.lock().pending.pop_front() {
                return job;
            }
            self.added.notified().await;
        }
    }
}

#[async_trait]
impl TaskQueue for MemoryQueue {
    async fn enqueue(&self, kind: &str, payload: Value) -> AppResult<String> {
        let id = {
            let mut jobs = self.jobs.lock();
            jobs.last_id += 1;
            let id = format!("job-{:04}", jobs.last_id);
            jobs.pending.push_back(QueuedJob {
                id: id.clone(),
                kind: kind.to_owned(),
                payload,
            });
            id
        };
        self.added.notify_one();
        Ok(id)
    }

    async fn dequeue(&self, timeout: Duration) -> AppResult<Option<QueuedJob>> {
        Ok(tokio::time::timeout(timeout, self.next()).await.ok())
    }
}
