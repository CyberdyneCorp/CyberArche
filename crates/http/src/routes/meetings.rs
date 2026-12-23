//! Notes from recorded meetings (ai-agent spec).

use crate::ApiState;
use crate::dto::{DocumentResponse, response};
use crate::extract::{AccessToken, Body, Created, Reply, Session, created, list, optional_id};
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, post};
use cyberarche_application::ports::meetings::MeetingSummary;
use cyberarche_application::use_cases::meeting_notes::NotesTarget;
use cyberarche_domain::ids::WorkspaceId;
use serde::Deserialize;

const RECENT: usize = 20;

pub fn routes() -> Router<ApiState> {
    let notes = "/api/v1/workspaces/{workspace_id}/meeting-notes";
    Router::new()
        .route("/api/v1/meetings", get(recordings))
        .route(notes, post(create_notes))
}

response!(RecordingResponse from MeetingSummary {
    id: String,
    status: String,
    captured_at: Option<String>,
    headline: Option<String>,
});

async fn recordings(
    session: Session,
    AccessToken(token): AccessToken,
) -> Reply<Vec<RecordingResponse>> {
    let notes = &session.cases.meeting_notes;
    list(notes.list_recordings(&token, RECENT).await?)
}

#[derive(Deserialize)]
struct NotesRequest {
    recording_id: String,
    teamspace_id: Option<String>,
}

async fn create_notes(
    session: Session,
    AccessToken(token): AccessToken,
    Path(workspace_id): Path<WorkspaceId>,
    Body(body): Body<NotesRequest>,
) -> Created<DocumentResponse> {
    let target = NotesTarget {
        workspace_id,
        teamspace_id: optional_id(body.teamspace_id),
    };
    let notes = &session.cases.meeting_notes;
    let document = notes.create_from_recording(&session.caller, target, &body.recording_id, &token);
    created(document.await?)
}
