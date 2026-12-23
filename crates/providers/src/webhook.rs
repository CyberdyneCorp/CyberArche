use crate::http::send;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::notifications::NotificationChannel;
use cyberarche_domain::notifications::Notification;
use reqwest::Client;
use serde_json::json;

/// Posts notifications to a URL, such as a Slack incoming webhook.
pub struct Webhook {
    pub url: String,
    pub http: Client,
}

#[async_trait]
impl NotificationChannel for Webhook {
    fn name(&self) -> &str {
        "webhook"
    }

    async fn send(
        &self,
        notification: &Notification,
        _recipient_email: Option<&str>,
    ) -> AppResult<()> {
        let body = json!({
            "kind": notification.kind,
            "snippet": notification.snippet,
            "actor": notification.actor_id,
            "document_id": notification.document_id,
        });
        send(self.http.post(&self.url).json(&body)).await?;
        Ok(())
    }
}
