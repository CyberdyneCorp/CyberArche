use crate::PostgresIngestions;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::rag::{IngestionRecord, IngestionRepository};
use cyberarche_domain::ids::WorkspaceId;
use sqlx::query;

impl Record for IngestionRecord {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            task_id: row.get("task_id")?,
            workspace_id: row.id("workspace_id")?,
            filename: row.get("filename")?,
            content_hash: row.get("content_hash")?,
            status: row.get::<String>("status")?.parse()?,
            created_at: row.get("created_at")?,
            error: row.get("error")?,
        })
    }
}

#[async_trait]
impl IngestionRepository for PostgresIngestions {
    async fn add(&self, record: &IngestionRecord) -> AppResult<()> {
        let insert = query(
            "INSERT INTO ingestion_tasks
                 (task_id, workspace_id, filename, content_hash, status, error, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(&record.task_id)
        .bind(record.workspace_id.as_str())
        .bind(&record.filename)
        .bind(&record.content_hash)
        .bind(record.status.as_str())
        .bind(&record.error)
        .bind(record.created_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(
        &self,
        workspace: &WorkspaceId,
        task_id: &str,
    ) -> AppResult<Option<IngestionRecord>> {
        let select =
            query("SELECT * FROM ingestion_tasks WHERE task_id = $1 AND workspace_id = $2");
        self.0
            .first(select.bind(task_id).bind(workspace.as_str()))
            .await
    }

    async fn by_hash(
        &self,
        workspace: &WorkspaceId,
        content_hash: &str,
    ) -> AppResult<Option<IngestionRecord>> {
        let select = query(
            "SELECT * FROM ingestion_tasks
             WHERE workspace_id = $1 AND content_hash = $2 ORDER BY created_at DESC LIMIT 1",
        );
        self.0
            .first(select.bind(workspace.as_str()).bind(content_hash))
            .await
    }

    async fn by_task_id(&self, task_id: &str) -> AppResult<Option<IngestionRecord>> {
        let select = query("SELECT * FROM ingestion_tasks WHERE task_id = $1");
        self.0.first(select.bind(task_id)).await
    }

    async fn list_for_workspace(&self, workspace: &WorkspaceId) -> AppResult<Vec<IngestionRecord>> {
        let select =
            query("SELECT * FROM ingestion_tasks WHERE workspace_id = $1 ORDER BY created_at");
        self.0.all(select.bind(workspace.as_str())).await
    }

    async fn update(&self, record: &IngestionRecord) -> AppResult<()> {
        let update = query("UPDATE ingestion_tasks SET status = $2, error = $3 WHERE task_id = $1")
            .bind(&record.task_id)
            .bind(record.status.as_str())
            .bind(&record.error);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete_by_filename(&self, workspace: &WorkspaceId, filename: &str) -> AppResult<()> {
        let delete = query("DELETE FROM ingestion_tasks WHERE workspace_id = $1 AND filename = $2");
        let delete = delete.bind(workspace.as_str()).bind(filename);
        self.0.execute(delete).await?;
        Ok(())
    }
}
