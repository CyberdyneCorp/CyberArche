use crate::PostgresAnnotations;
use crate::database::{Columns, Record};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::annotations::AnnotationRepository;
use cyberarche_domain::annotations::{Anchor, Annotation, AnnotationColour};
use cyberarche_domain::ids::DocumentId;
use sqlx::types::Json;
use sqlx::{query, query_scalar};

impl Record for Annotation {
    fn read(row: &Columns) -> AppResult<Self> {
        let colour: String = row.get("colour")?;
        let colour = AnnotationColour::parse(&colour);
        Ok(Self {
            id: row.get("id")?,
            document_id: row.id("document_id")?,
            author_id: row.id("author_id")?,
            anchor: row.get::<Json<Anchor>>("anchor")?.0,
            colour: colour.context("unknown stored colour")?,
            note: row.get("note")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }
}

#[async_trait]
impl AnnotationRepository for PostgresAnnotations {
    async fn add(&self, annotation: &Annotation) -> AppResult<()> {
        let insert = query(
            "INSERT INTO annotations
                 (id, document_id, author_id, anchor, colour, note, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(&annotation.id)
        .bind(annotation.document_id.as_str())
        .bind(annotation.author_id.as_str())
        .bind(Json(&annotation.anchor))
        .bind(annotation.colour.as_str())
        .bind(&annotation.note)
        .bind(annotation.created_at)
        .bind(annotation.updated_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Annotation>> {
        let select = query("SELECT * FROM annotations WHERE id = $1 AND document_id = $2");
        self.0.first(select.bind(id).bind(document.as_str())).await
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Annotation>> {
        let select =
            query("SELECT * FROM annotations WHERE document_id = $1 ORDER BY created_at, id");
        self.0.all(select.bind(document.as_str())).await
    }

    async fn count(&self, document: &DocumentId) -> AppResult<usize> {
        let count = query_scalar("SELECT count(*) FROM annotations WHERE document_id = $1");
        let count = count.bind(document.as_str()).fetch_one(self.0.pool()).await;
        let count: i64 = count.map_err(anyhow::Error::from)?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    async fn update(&self, annotation: &Annotation) -> AppResult<()> {
        let update = query(
            "UPDATE annotations SET anchor = $2, colour = $3, note = $4, updated_at = $5
             WHERE id = $1",
        )
        .bind(&annotation.id)
        .bind(Json(&annotation.anchor))
        .bind(annotation.colour.as_str())
        .bind(&annotation.note)
        .bind(annotation.updated_at);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn remove(&self, document: &DocumentId, id: &str) -> AppResult<()> {
        let delete = query("DELETE FROM annotations WHERE id = $1 AND document_id = $2");
        self.0
            .execute(delete.bind(id).bind(document.as_str()))
            .await?;
        Ok(())
    }
}
