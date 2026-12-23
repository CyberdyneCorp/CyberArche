//! Reminders for date properties (collections-reminders spec).

use crate::error::AppResult;
use crate::ports::collections::{CollectionRepository, ReminderStateRepository};
use crate::ports::repositories::DocumentRepository;
use crate::ports::telemetry::IdGenerator;
use crate::use_cases::notifications::NotificationDispatcher;
use chrono::{DateTime, Duration, Utc};
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType};
use cyberarche_domain::documents::Document;
use cyberarche_domain::notifications::Notification;
use cyberarche_domain::pydatetime::PyDateTime;
use cyberarche_domain::pyvalue::py_str;
use std::sync::Arc;

/// Notifies a row's creator once per date value, when the date minus the lead
/// time has passed. A failing row or collection is logged and skipped.
pub struct CollectionReminderUseCases {
    pub collections: Arc<dyn CollectionRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub reminders: Arc<dyn ReminderStateRepository>,
    pub dispatcher: Arc<NotificationDispatcher>,
    pub ids: Arc<dyn IdGenerator>,
}

impl CollectionReminderUseCases {
    /// Sends the reminders that are due and returns how many were sent.
    pub async fn run_due(&self, now: DateTime<Utc>) -> AppResult<usize> {
        let mut sent = 0;
        for collection in self.collections.list_all().await? {
            match self.sweep(&collection, now).await {
                Ok(count) => sent += count,
                Err(error) => {
                    tracing::error!(collection = %collection.id, %error, "reminder sweep failed");
                }
            }
        }
        Ok(sent)
    }

    async fn sweep(&self, collection: &Collection, now: DateTime<Utc>) -> AppResult<usize> {
        let armed = |property: &&PropertyDef| {
            property.kind == PropertyType::Date && property.reminder_minutes >= 0
        };
        let properties: Vec<_> = collection.properties.iter().filter(armed).collect();
        if properties.is_empty() {
            return Ok(0);
        }
        let rows = self
            .documents
            .list_by_collection(&collection.tenant_id, &collection.id)
            .await?;
        let mut sent = 0;
        for row in &rows {
            for property in &properties {
                match self.remind(row, property, now).await {
                    Ok(fired) => sent += usize::from(fired),
                    Err(error) => {
                        tracing::error!(row = %row.id, property = property.id, %error, "reminder failed");
                    }
                }
            }
        }
        Ok(sent)
    }

    async fn remind(
        &self,
        row: &Document,
        property: &PropertyDef,
        now: DateTime<Utc>,
    ) -> AppResult<bool> {
        let Some(value) = row.properties.get(&property.id).map(py_str) else {
            return Ok(false);
        };
        if !is_due(&value, property.reminder_minutes, now)
            || self
                .reminders
                .was_reminded(&row.id, &property.id, &value)
                .await?
        {
            return Ok(false);
        }
        let title = match row.title.as_str() {
            "" => "Untitled",
            title => title,
        };
        let notification = Notification {
            id: self.ids.new_id().into(),
            tenant_id: row.tenant_id.clone(),
            recipient_id: row.created_by.clone(),
            kind: "reminder".to_owned(),
            actor_id: row.created_by.clone(),
            document_id: Some(row.id.clone()),
            comment_id: None,
            snippet: format!("Reminder: '{}' for '{title}' is due", property.name),
            created_at: now,
            read: false,
        };
        self.dispatcher.notify(&notification).await?;
        self.reminders
            .mark_reminded(&row.id, &property.id, &value)
            .await?;
        Ok(true)
    }
}

/// Whether the date in `value`, minus the lead time, has passed. Text that is
/// not a date is never due.
fn is_due(value: &str, lead_minutes: i32, now: DateTime<Utc>) -> bool {
    PyDateTime::parse(value.trim())
        .and_then(|date| date.as_utc())
        .and_then(|date| date.checked_sub_signed(Duration::minutes(lead_minutes.into())))
        .is_some_and(|fire_at| fire_at <= now)
}
