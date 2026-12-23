//! Images in documents (file-uploads spec).

use crate::ApiState;
use crate::dto::response;
use crate::error::ApiError;
use crate::extract::{Created, Session, Upload, created};
use axum::Router;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use cyberarche_application::use_cases::files::UploadedFile;
use cyberarche_domain::ids::WorkspaceId;

/// Every upload gets a new id, so what an id stands for never changes.
const FOREVER: &str = "private, max-age=31536000, immutable";

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/workspaces/{workspace_id}/files";
    Router::new()
        .route(base, post(upload))
        .route(&format!("{base}/{{file_id}}"), get(download))
}

response!(UploadResponse from UploadedFile {
    id: String,
    url: String,
    content_type: &'static str,
});

async fn upload(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Upload(file): Upload,
) -> Created<UploadResponse> {
    let files = &session.cases.files;
    created(
        files
            .upload_image(&session.caller, &id, file.content)
            .await?,
    )
}

async fn download(
    session: Session,
    Path((id, file)): Path<(WorkspaceId, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let file = session.cases.files.get_file(&session.caller, &id, &file);
    let missing = ApiError::Status(StatusCode::NOT_FOUND, "file not found");
    let file = file.await?.ok_or(missing)?;
    let headers = [
        (CONTENT_TYPE, file.content_type),
        (CACHE_CONTROL, FOREVER.to_owned()),
    ];
    Ok((headers, file.content))
}
