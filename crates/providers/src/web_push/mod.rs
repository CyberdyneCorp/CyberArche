//! Notifications to browsers (RFC 8030), encrypted for each subscription.

mod encryption;
mod vapid;

use crate::http::send;
use anyhow::{Context, ensure};
use async_trait::async_trait;
use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use cyberarche_application::AppResult;
use cyberarche_application::ports::notifications::{
    NotificationChannel, PushSubscriptionRepository,
};
use cyberarche_domain::notifications::Notification;
use cyberarche_domain::push::PushSubscription;
use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING};
use reqwest::{Client, StatusCode, Url};
use serde_json::json;
use std::sync::Arc;

pub use vapid::VapidKey;

/// Writes without padding and reads either way.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Sends to every browser of the recipient. A failure for one of them is logged
/// and does not affect the others.
pub struct WebPush {
    pub subscriptions: Arc<dyn PushSubscriptionRepository>,
    pub key: VapidKey,
    /// Whom a push service can contact, as a `mailto:` or `https:` URL.
    pub subject: String,
    pub http: Client,
}

impl WebPush {
    async fn deliver(&self, subscription: &PushSubscription, payload: &str) -> anyhow::Result<()> {
        let endpoint = Url::parse(&subscription.endpoint).context("invalid endpoint")?;
        let authorization = self.key.authorization(&endpoint, &self.subject);
        let receiver = BASE64.decode(&subscription.p256dh).context("invalid key")?;
        let secret = BASE64
            .decode(&subscription.auth)
            .context("invalid secret")?;
        let body = encryption::encrypt(payload.as_bytes(), &receiver, &secret)?;
        let request = self.http.post(endpoint);
        let request = request
            .header(AUTHORIZATION, authorization)
            .header(CONTENT_ENCODING, "aes128gcm")
            .header("ttl", "0")
            .body(body);
        let status = send(request).await?.status();
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE) {
            let expired = self
                .subscriptions
                .remove_by_endpoint(&subscription.endpoint);
            return Ok(expired.await?);
        }
        ensure!(status.is_success(), "the push service answered {status}");
        Ok(())
    }
}

#[async_trait]
impl NotificationChannel for WebPush {
    fn name(&self) -> &str {
        "push"
    }

    async fn send(
        &self,
        notification: &Notification,
        _recipient_email: Option<&str>,
    ) -> AppResult<()> {
        let owner = (&notification.tenant_id, &notification.recipient_id);
        let subscriptions = self.subscriptions.list_for_user(owner.0, owner.1).await?;
        let payload = json!({
            "title": title(&notification.kind),
            "body": notification.snippet,
            "kind": notification.kind,
            "document_id": notification.document_id,
        });
        let payload = payload.to_string();
        for subscription in &subscriptions {
            if let Err(error) = self.deliver(subscription, &payload).await {
                tracing::warn!("web push delivery failed: {error:#}");
            }
        }
        Ok(())
    }
}

fn title(kind: &str) -> &'static str {
    match kind {
        "mention" => "New mention",
        "agent_task" => "Agent result",
        "digest" => "Notification digest",
        _ => "Notification",
    }
}
