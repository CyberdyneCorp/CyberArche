//! Connecting a Google account (google-workspace-connector spec).

use crate::ApiState;
use crate::dto::OptionalTime;
use crate::error::ApiError;
use crate::extract::{Body, Done, Params, Reply, Session, done};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use cyberarche_application::UseCases;
use cyberarche_application::ports::google_workspace::NewCalendarEvent;
use cyberarche_application::use_cases::google_workspace::GoogleWorkspaceUseCases;
use cyberarche_domain::google_workspace::GoogleConnection;
use cyberarche_domain::ids::WorkspaceId;
use serde::{Deserialize, Serialize};

const CONNECTED_PAGE: &str = "<!doctype html><meta charset=utf-8>\
    <body style='font-family:sans-serif;padding:40px'>\
    <h2>Google connected ✓</h2><p>You can close this tab and return to \
    CyberArche.</p><script>window.close?.()</script></body>";

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/google";
    Router::new()
        .route(base, delete(disconnect))
        .route(&format!("{base}/status"), get(status))
        .route(&format!("{base}/connect"), get(connect))
        .route(&format!("{base}/calendar/events"), post(create_event))
        .route("/api/v1/google/callback", get(callback))
}

fn configured(cases: &UseCases) -> Result<&GoogleWorkspaceUseCases, ApiError> {
    let missing = ApiError::Status(StatusCode::NOT_FOUND, "Google connector not configured");
    cases.google.as_deref().ok_or(missing)
}

#[derive(Serialize, Default)]
struct StatusResponse {
    connected: bool,
    configured: bool,
    email: Option<String>,
    status: Option<String>,
    scopes: Vec<String>,
    expires_at: OptionalTime,
}

impl From<GoogleConnection> for StatusResponse {
    fn from(connection: GoogleConnection) -> Self {
        Self {
            connected: connection.is_usable(),
            configured: true,
            email: Some(connection.google_email),
            status: Some(connection.status),
            scopes: connection.scopes,
            expires_at: connection.token_expires_at.into(),
        }
    }
}

async fn status(session: Session, Path(id): Path<WorkspaceId>) -> Reply<StatusResponse> {
    let Some(google) = &session.cases.google else {
        return Ok(Json(StatusResponse::default()));
    };
    let connection = google.status(&session.caller, &id).await?;
    let disconnected = || StatusResponse {
        configured: true,
        ..StatusResponse::default()
    };
    Ok(Json(connection.map_or_else(disconnected, Into::into)))
}

#[derive(Deserialize)]
struct ConnectQuery {
    /// Comma-separated.
    groups: String,
}

#[derive(Serialize)]
struct ConnectResponse {
    url: String,
}

async fn connect(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Params(query): Params<ConnectQuery>,
) -> Reply<ConnectResponse> {
    let google = configured(&session.cases)?;
    let groups = query.groups.split(',').map(str::trim);
    let groups = groups.filter(|group| !group.is_empty()).map(str::to_owned);
    let groups: Vec<String> = groups.collect();
    let url = google.connect(&session.caller, &id, &groups).await?;
    Ok(Json(ConnectResponse { url }))
}

#[derive(Deserialize)]
struct CallbackQuery {
    #[serde(default)]
    state: String,
    #[serde(default)]
    code: String,
}

/// Google sends the browser here, without a token. The sealed state says who
/// started the connection.
async fn callback(
    State(state): State<ApiState>,
    Params(query): Params<CallbackQuery>,
) -> Result<Html<&'static str>, ApiError> {
    let google = configured(&state.cases)?;
    if query.state.is_empty() || query.code.is_empty() {
        let missing = "missing state or code";
        return Err(ApiError::Status(StatusCode::BAD_REQUEST, missing));
    }
    google.complete_connect(&query.state, &query.code).await?;
    Ok(Html(CONNECTED_PAGE))
}

async fn disconnect(session: Session, Path(id): Path<WorkspaceId>) -> Done {
    let google = configured(&session.cases)?;
    google.disconnect(&session.caller, &id).await?;
    done()
}

#[derive(Deserialize)]
struct CreateEventRequest {
    summary: String,
    start: String,
    end: String,
    #[serde(default)]
    attendees: Vec<String>,
}

#[derive(Serialize)]
struct CreateEventResponse {
    event_id: String,
}

/// Only people can do this; the assistant has no tool for it.
async fn create_event(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<CreateEventRequest>,
) -> Reply<CreateEventResponse> {
    let google = configured(&session.cases)?;
    let event = NewCalendarEvent {
        summary: body.summary,
        start: body.start,
        end: body.end,
        attendees: body.attendees,
    };
    let created = google.calendar_create_event(&session.caller, &id, &event);
    let event_id = created.await?;
    Ok(Json(CreateEventResponse { event_id }))
}
