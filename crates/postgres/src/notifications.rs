use crate::database::{Columns, Record, limit};
use crate::{PostgresNotificationPreferences, PostgresNotifications};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::ports::notifications::{
    NotificationPreferencesRepository, NotificationRepository,
};
use cyberarche_domain::ids::{DocumentId, NotificationId, TenantId, UserId};
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use sqlx::{query, query_scalar};

impl Record for Notification {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            recipient_id: row.id("recipient_id")?,
            kind: row.get("kind")?,
            actor_id: row.id("actor_id")?,
            document_id: row.optional_id("document_id")?,
            comment_id: row.get("comment_id")?,
            snippet: row.get("snippet")?,
            created_at: row.get("created_at")?,
            read: row.get("read")?,
        })
    }
}

impl Record for NotificationPreferences {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            tenant_id: row.id("tenant_id")?,
            user_id: row.id("user_id")?,
            email_enabled: row.get("email_enabled")?,
            push_enabled: row.get("push_enabled")?,
            mentions_enabled: row.get("mentions_enabled")?,
            agent_results_enabled: row.get("agent_results_enabled")?,
            email: row.get("email")?,
            last_digest_at: row.get("last_digest_at")?,
        })
    }
}

#[async_trait]
impl NotificationRepository for PostgresNotifications {
    async fn add(&self, notification: &Notification) -> AppResult<()> {
        let insert = query(
            "INSERT INTO notifications
                 (id, tenant_id, recipient_id, kind, actor_id, document_id,
                  comment_id, snippet, read, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(notification.id.as_str())
        .bind(notification.tenant_id.as_str())
        .bind(notification.recipient_id.as_str())
        .bind(&notification.kind)
        .bind(notification.actor_id.as_str())
        .bind(notification.document_id.as_ref().map(DocumentId::as_str))
        .bind(&notification.comment_id)
        .bind(&notification.snippet)
        .bind(notification.read)
        .bind(notification.created_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
        count: usize,
    ) -> AppResult<Vec<Notification>> {
        let select = query(
            "SELECT * FROM notifications
             WHERE tenant_id = $1 AND recipient_id = $2 ORDER BY created_at DESC LIMIT $3",
        )
        .bind(tenant.as_str())
        .bind(user.as_str())
        .bind(limit(count));
        self.0.all(select).await
    }

    async fn unread_count(&self, tenant: &TenantId, user: &UserId) -> AppResult<usize> {
        let count = query_scalar(
            "SELECT count(*) FROM notifications
             WHERE tenant_id = $1 AND recipient_id = $2 AND read = FALSE",
        );
        let count = count.bind(tenant.as_str()).bind(user.as_str());
        let count = count.fetch_one(self.0.pool()).await;
        let count: i64 = count.map_err(anyhow::Error::from)?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    async fn unread_since(
        &self,
        tenant: &TenantId,
        user: &UserId,
        since: Option<DateTime<Utc>>,
    ) -> AppResult<Vec<Notification>> {
        let select = query(
            "SELECT * FROM notifications
             WHERE tenant_id = $1 AND recipient_id = $2 AND read = FALSE
               AND ($3::timestamptz IS NULL OR created_at > $3)
             ORDER BY created_at DESC",
        )
        .bind(tenant.as_str())
        .bind(user.as_str())
        .bind(since);
        self.0.all(select).await
    }

    async fn mark_read(
        &self,
        tenant: &TenantId,
        user: &UserId,
        id: &NotificationId,
    ) -> AppResult<()> {
        let update = query(
            "UPDATE notifications SET read = TRUE
             WHERE id = $1 AND tenant_id = $2 AND recipient_id = $3",
        )
        .bind(id.as_str())
        .bind(tenant.as_str())
        .bind(user.as_str());
        self.0.execute(update).await?;
        Ok(())
    }

    async fn mark_all_read(&self, tenant: &TenantId, user: &UserId) -> AppResult<()> {
        let update = query(
            "UPDATE notifications SET read = TRUE
             WHERE tenant_id = $1 AND recipient_id = $2 AND read = FALSE",
        );
        let update = update.bind(tenant.as_str()).bind(user.as_str());
        self.0.execute(update).await?;
        Ok(())
    }
}

#[async_trait]
impl NotificationPreferencesRepository for PostgresNotificationPreferences {
    async fn get(
        &self,
        tenant: &TenantId,
        user: &UserId,
    ) -> AppResult<Option<NotificationPreferences>> {
        let select =
            query("SELECT * FROM notification_preferences WHERE tenant_id = $1 AND user_id = $2");
        let select = select.bind(tenant.as_str()).bind(user.as_str());
        self.0.first(select).await
    }

    async fn upsert(&self, preferences: &NotificationPreferences) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO notification_preferences
                 (tenant_id, user_id, email_enabled, push_enabled,
                  mentions_enabled, agent_results_enabled, email, last_digest_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (tenant_id, user_id) DO UPDATE SET
                 email_enabled = EXCLUDED.email_enabled,
                 push_enabled = EXCLUDED.push_enabled,
                 mentions_enabled = EXCLUDED.mentions_enabled,
                 agent_results_enabled = EXCLUDED.agent_results_enabled,
                 email = EXCLUDED.email,
                 last_digest_at = EXCLUDED.last_digest_at",
        )
        .bind(preferences.tenant_id.as_str())
        .bind(preferences.user_id.as_str())
        .bind(preferences.email_enabled)
        .bind(preferences.push_enabled)
        .bind(preferences.mentions_enabled)
        .bind(preferences.agent_results_enabled)
        .bind(&preferences.email)
        .bind(preferences.last_digest_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn list_email_recipients(&self) -> AppResult<Vec<NotificationPreferences>> {
        let select = query(
            "SELECT * FROM notification_preferences
             WHERE email_enabled = TRUE AND email IS NOT NULL AND email <> ''",
        );
        self.0.all(select).await
    }

    async fn mark_digested(
        &self,
        tenant: &TenantId,
        user: &UserId,
        at: DateTime<Utc>,
    ) -> AppResult<()> {
        let update = query(
            "UPDATE notification_preferences SET last_digest_at = $3
             WHERE tenant_id = $1 AND user_id = $2",
        );
        let update = update.bind(tenant.as_str()).bind(user.as_str()).bind(at);
        self.0.execute(update).await?;
        Ok(())
    }
}
