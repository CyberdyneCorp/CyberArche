use crate::PostgresReminderState;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::collections::ReminderStateRepository;
use cyberarche_domain::ids::DocumentId;
use sqlx::{query, query_scalar};

#[async_trait]
impl ReminderStateRepository for PostgresReminderState {
    async fn was_reminded(
        &self,
        document: &DocumentId,
        property: &str,
        value: &str,
    ) -> AppResult<bool> {
        let select = query_scalar(
            "SELECT reminded_value FROM collection_reminders
             WHERE document_id = $1 AND property_id = $2",
        );
        let select = select.bind(document.as_str()).bind(property);
        let reminded = select.fetch_optional(self.0.pool()).await;
        let reminded: Option<String> = reminded.map_err(anyhow::Error::from)?;
        Ok(reminded.as_deref() == Some(value))
    }

    async fn mark_reminded(
        &self,
        document: &DocumentId,
        property: &str,
        value: &str,
    ) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO collection_reminders (document_id, property_id, reminded_value)
             VALUES ($1, $2, $3)
             ON CONFLICT (document_id, property_id) DO UPDATE
                 SET reminded_value = EXCLUDED.reminded_value",
        );
        let upsert = upsert.bind(document.as_str()).bind(property).bind(value);
        self.0.execute(upsert).await?;
        Ok(())
    }
}
