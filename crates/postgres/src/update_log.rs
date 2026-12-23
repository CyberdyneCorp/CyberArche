use crate::PostgresUpdateLog;
use crate::database::{Columns, Record, commit, execute_in};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::crdt::{LoggedUpdate, UpdateLog};
use cyberarche_domain::ids::DocumentId;
use sqlx::{query, query_scalar};

impl Record for LoggedUpdate {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            seq: row.get("id")?,
            document_id: row.id("document_id")?,
            update: row.get("update")?,
            origin: row.get("origin")?,
            created_at: row.get("created_at")?,
        })
    }
}

#[async_trait]
impl UpdateLog for PostgresUpdateLog {
    async fn append(
        &self,
        document: &DocumentId,
        update: &[u8],
        origin: Option<&str>,
    ) -> AppResult<LoggedUpdate> {
        let insert = query(
            "INSERT INTO crdt_updates (document_id, update, origin) VALUES ($1, $2, $3)
             RETURNING *",
        );
        let insert = insert.bind(document.as_str()).bind(update).bind(origin);
        let logged = self.0.first(insert).await?;
        Ok(logged.context("the logged update was not returned")?)
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<LoggedUpdate>> {
        let select = query("SELECT * FROM crdt_updates WHERE document_id = $1 ORDER BY id");
        self.0.all(select.bind(document.as_str())).await
    }

    async fn count(&self, document: &DocumentId) -> AppResult<usize> {
        let count = query_scalar("SELECT count(*) FROM crdt_updates WHERE document_id = $1");
        let count = count.bind(document.as_str()).fetch_one(self.0.pool()).await;
        let count: i64 = count.map_err(anyhow::Error::from)?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    async fn replace_with(
        &self,
        document: &DocumentId,
        merged: &[u8],
        up_to_seq: i64,
    ) -> AppResult<()> {
        let mut transaction = self.0.begin().await?;
        let delete = query("DELETE FROM crdt_updates WHERE document_id = $1 AND id <= $2");
        let delete = delete.bind(document.as_str()).bind(up_to_seq);
        execute_in(&mut transaction, delete).await?;
        let insert = query(
            "INSERT INTO crdt_updates (document_id, update, origin) VALUES ($1, $2, 'compaction')",
        );
        let insert = insert.bind(document.as_str()).bind(merged);
        execute_in(&mut transaction, insert).await?;
        commit(transaction).await
    }
}
