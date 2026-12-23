use crate::PostgresSnapshots;
use crate::database::{Columns, Record};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::ports::repositories::SnapshotRepository;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::ids::{DocumentId, SnapshotId, UserId};
use cyberarche_domain::snapshots::Snapshot;
use sqlx::query;
use sqlx::types::Json;

impl Record for Snapshot {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            document_id: row.id("document_id")?,
            seq: row.get::<i32>("seq")?.into(),
            content: row.json("content")?,
            state_vector: row.get("state_vector")?,
            created_at: row.get("created_at")?,
            restored_from: row.optional_id("restored_from")?,
            created_by: row.optional_id("created_by")?,
            label: row.get("label")?,
        })
    }
}

#[async_trait]
impl SnapshotRepository for PostgresSnapshots {
    async fn add(&self, snapshot: &Snapshot) -> AppResult<()> {
        let seq = i32::try_from(snapshot.seq).context("snapshot number")?;
        let insert = query(
            "INSERT INTO snapshots
                 (id, document_id, seq, content, state_vector, created_at,
                  restored_from, created_by, label)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(snapshot.id.as_str())
        .bind(snapshot.document_id.as_str())
        .bind(seq)
        .bind(Json(&snapshot.content))
        .bind(&snapshot.state_vector)
        .bind(snapshot.created_at)
        .bind(snapshot.restored_from.as_ref().map(SnapshotId::as_str))
        .bind(snapshot.created_by.as_ref().map(UserId::as_str))
        .bind(&snapshot.label);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, document: &DocumentId, id: &SnapshotId) -> AppResult<Option<Snapshot>> {
        let select = query("SELECT * FROM snapshots WHERE id = $1 AND document_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(document.as_str()))
            .await
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Snapshot>> {
        let select = query("SELECT * FROM snapshots WHERE document_id = $1 ORDER BY seq");
        self.0.all(select.bind(document.as_str())).await
    }

    async fn latest(&self, document: &DocumentId) -> AppResult<Option<Snapshot>> {
        let select =
            query("SELECT * FROM snapshots WHERE document_id = $1 ORDER BY seq DESC LIMIT 1");
        self.0.first(select.bind(document.as_str())).await
    }

    async fn set_label(
        &self,
        document: &DocumentId,
        id: &SnapshotId,
        label: Option<&str>,
    ) -> AppResult<Snapshot> {
        let update =
            query("UPDATE snapshots SET label = $3 WHERE id = $1 AND document_id = $2 RETURNING *");
        let update = update.bind(id.as_str()).bind(document.as_str()).bind(label);
        let updated = self.0.first(update).await?;
        updated.ok_or_else(|| AppError::not_found("snapshot not found"))
    }
}
