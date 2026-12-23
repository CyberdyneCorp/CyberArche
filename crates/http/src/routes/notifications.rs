//! The caller's inbox and how they are notified (notifications spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Done, Reply, Session, done, list, reply};
use crate::lax;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use cyberarche_application::use_cases::notifications::PreferenceToggles;
use cyberarche_domain::ids::{DocumentId, NotificationId, UserId};
use cyberarche_domain::notifications::{Notification, NotificationPreferences};
use serde::{Deserialize, Serialize};

const NEWEST: usize = 50;

pub fn routes() -> Router<ApiState> {
    Router::new()
        .route("/api/v1/notifications", get(list_newest))
        .route("/api/v1/notifications/unread-count", get(unread_count))
        .route("/api/v1/notifications/read-all", post(mark_all_read))
        .route(
            "/api/v1/notifications/{notification_id}/read",
            post(mark_read),
        )
        .route(
            "/api/v1/notification-preferences",
            get(preferences).put(update_preferences),
        )
        .route("/api/v1/push/vapid-public-key", get(push_key))
        .route(
            "/api/v1/push/subscriptions",
            post(subscribe).delete(unsubscribe),
        )
}

response!(NotificationResponse from Notification {
    id: NotificationId,
    kind: String,
    actor_id: UserId,
    document_id: Option<DocumentId>,
    comment_id: Option<String>,
    snippet: String,
    read: bool,
    created_at: Time,
});

async fn list_newest(session: Session) -> Reply<Vec<NotificationResponse>> {
    let notifications = &session.cases.notifications;
    list(notifications.list(&session.caller, NEWEST).await?)
}

#[derive(Serialize)]
struct CountResponse {
    count: usize,
}

async fn unread_count(session: Session) -> Reply<CountResponse> {
    let count = session.cases.notifications.unread_count(&session.caller);
    let count = count.await?;
    Ok(Json(CountResponse { count }))
}

async fn mark_read(session: Session, Path(id): Path<NotificationId>) -> Done {
    let notifications = &session.cases.notifications;
    notifications.mark_read(&session.caller, &id).await?;
    done()
}

async fn mark_all_read(session: Session) -> Done {
    session
        .cases
        .notifications
        .mark_all_read(&session.caller)
        .await?;
    done()
}

response!(PreferencesResponse from NotificationPreferences {
    email_enabled: bool,
    push_enabled: bool,
    mentions_enabled: bool,
    agent_results_enabled: bool,
});

#[derive(Deserialize)]
struct PreferencesRequest {
    #[serde(deserialize_with = "lax::flag")]
    email_enabled: bool,
    #[serde(deserialize_with = "lax::flag")]
    push_enabled: bool,
    #[serde(deserialize_with = "lax::flag")]
    mentions_enabled: bool,
    #[serde(deserialize_with = "lax::flag")]
    agent_results_enabled: bool,
}

async fn preferences(session: Session) -> Reply<PreferencesResponse> {
    reply(
        session
            .cases
            .notification_prefs
            .get(&session.caller)
            .await?,
    )
}

async fn update_preferences(
    session: Session,
    Body(body): Body<PreferencesRequest>,
) -> Reply<PreferencesResponse> {
    let toggles = PreferenceToggles {
        email_enabled: body.email_enabled,
        push_enabled: body.push_enabled,
        mentions_enabled: body.mentions_enabled,
        agent_results_enabled: body.agent_results_enabled,
    };
    let preferences = &session.cases.notification_prefs;
    reply(preferences.update(&session.caller, toggles).await?)
}

#[derive(Serialize)]
struct PushKeyResponse {
    /// Empty when browser push is not available.
    key: String,
}

async fn push_key(State(state): State<ApiState>) -> Json<PushKeyResponse> {
    let key = state.settings.push_public_key.clone();
    Json(PushKeyResponse { key })
}

/// What browsers produce for a `PushSubscription`.
#[derive(Deserialize)]
struct SubscribeRequest {
    endpoint: String,
    keys: PushKeys,
}

#[derive(Deserialize)]
struct PushKeys {
    p256dh: String,
    auth: String,
}

async fn subscribe(session: Session, Body(body): Body<SubscribeRequest>) -> Done {
    let PushKeys { p256dh, auth } = body.keys;
    let subscriptions = &session.cases.push_subscriptions;
    subscriptions
        .subscribe(&session.caller, &body.endpoint, &p256dh, &auth)
        .await?;
    done()
}

#[derive(Deserialize)]
struct UnsubscribeRequest {
    endpoint: String,
}

async fn unsubscribe(session: Session, Body(body): Body<UnsubscribeRequest>) -> Done {
    let subscriptions = &session.cases.push_subscriptions;
    subscriptions
        .unsubscribe(&session.caller, &body.endpoint)
        .await?;
    done()
}
