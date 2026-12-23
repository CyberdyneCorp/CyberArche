use crate::database::{Columns, Record};
use crate::{PostgresComments, PostgresShareLinks};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::sharing::{CommentRepository, ShareLinkRepository};
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId};
use cyberarche_domain::sharing::{Comment, ShareLink, SharePermission};
use sqlx::query;

impl Record for ShareLink {
    fn read(row: &Columns) -> AppResult<Self> {
        let permission: String = row.get("permission")?;
        let permission = SharePermission::parse(&permission);
        Ok(Self {
            id: row.id("id")?,
            document_id: row.id("document_id")?,
            permission: permission.context("unknown stored permission")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            expires_at: row.get("expires_at")?,
            revoked_at: row.get("revoked_at")?,
        })
    }
}

impl Record for Comment {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.get("id")?,
            document_id: row.id("document_id")?,
            block_id: row.get("block_id")?,
            author_id: row.id("author_id")?,
            body: row.get("body")?,
            created_at: row.get("created_at")?,
            resolved_at: row.get("resolved_at")?,
            resolved_by: row.optional_id("resolved_by")?,
        })
    }
}

#[async_trait]
impl ShareLinkRepository for PostgresShareLinks {
    async fn add(&self, link: &ShareLink) -> AppResult<()> {
        let insert = query(
            "INSERT INTO share_links
                 (id, document_id, permission, created_by, created_at, expires_at, revoked_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(link.id.as_str())
        .bind(link.document_id.as_str())
        .bind(link.permission.as_str())
        .bind(link.created_by.as_str())
        .bind(link.created_at)
        .bind(link.expires_at)
        .bind(link.revoked_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, id: &ShareLinkId) -> AppResult<Option<ShareLink>> {
        let select = query("SELECT * FROM share_links WHERE id = $1");
        self.0.first(select.bind(id.as_str())).await
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<ShareLink>> {
        let select = query("SELECT * FROM share_links WHERE document_id = $1 ORDER BY created_at");
        self.0.all(select.bind(document.as_str())).await
    }

    async fn update(&self, link: &ShareLink) -> AppResult<()> {
        let update = query("UPDATE share_links SET expires_at = $2, revoked_at = $3 WHERE id = $1")
            .bind(link.id.as_str())
            .bind(link.expires_at)
            .bind(link.revoked_at);
        self.0.execute(update).await?;
        Ok(())
    }
}

#[async_trait]
impl CommentRepository for PostgresComments {
    async fn add(&self, comment: &Comment) -> AppResult<()> {
        let insert = query(
            "INSERT INTO comments
                 (id, document_id, block_id, author_id, body, created_at,
                  resolved_at, resolved_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(&comment.id)
        .bind(comment.document_id.as_str())
        .bind(&comment.block_id)
        .bind(comment.author_id.as_str())
        .bind(&comment.body)
        .bind(comment.created_at)
        .bind(comment.resolved_at)
        .bind(comment.resolved_by.as_ref().map(UserId::as_str));
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, document: &DocumentId, id: &str) -> AppResult<Option<Comment>> {
        let select = query("SELECT * FROM comments WHERE id = $1 AND document_id = $2");
        self.0.first(select.bind(id).bind(document.as_str())).await
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Comment>> {
        let select = query("SELECT * FROM comments WHERE document_id = $1 ORDER BY created_at");
        self.0.all(select.bind(document.as_str())).await
    }

    async fn update(&self, comment: &Comment) -> AppResult<()> {
        let update = query("UPDATE comments SET resolved_at = $2, resolved_by = $3 WHERE id = $1")
            .bind(&comment.id)
            .bind(comment.resolved_at)
            .bind(comment.resolved_by.as_ref().map(UserId::as_str));
        self.0.execute(update).await?;
        Ok(())
    }
}
