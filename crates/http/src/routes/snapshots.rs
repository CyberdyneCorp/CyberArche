//! Versions of a document (version-history spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::error::{ApiError, Problem};
use crate::extract::{Body, Created, Params, Reply, Session, created, list, optional_id, reply};
use axum::Router;
use axum::extract::Path;
use axum::routing::{get, patch, post};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cyberarche_application::use_cases::snapshots::NewSnapshot;
use cyberarche_domain::ids::{DocumentId, SnapshotId, UserId};
use cyberarche_domain::snapshots::{BlockDiff, Snapshot};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub fn routes() -> Router<ApiState> {
    let base = "/api/v1/documents/{document_id}/snapshots";
    let one = format!("{base}/{{snapshot_id}}");
    Router::new()
        .route(base, get(list_snapshots).post(record))
        .route(&format!("{base}/diff"), get(diff))
        .route(&one, patch(rename))
        .route(&format!("{one}/restore"), post(restore))
}

response!(SnapshotResponse from Snapshot {
    id: SnapshotId,
    document_id: DocumentId,
    seq: i64,
    created_at: Time,
    restored_from: Option<SnapshotId>,
    created_by: Option<UserId>,
    label: Option<String>,
});

#[derive(Serialize)]
struct SnapshotDetailResponse {
    #[serde(flatten)]
    snapshot: SnapshotResponse,
    content: Map<String, Value>,
}

impl From<Snapshot> for SnapshotDetailResponse {
    fn from(mut snapshot: Snapshot) -> Self {
        Self {
            content: std::mem::take(&mut snapshot.content),
            snapshot: snapshot.into(),
        }
    }
}

#[derive(Deserialize)]
struct RecordRequest {
    content: Map<String, Value>,
    #[serde(default)]
    state_vector_b64: String,
    label: Option<String>,
}

/// Characters outside the alphabet, such as line breaks, are skipped.
fn decode_state_vector(text: &str) -> Result<Vec<u8>, ApiError> {
    let in_alphabet = |c: &char| c.is_ascii_alphanumeric() || "+/=".contains(*c);
    let text: String = text.chars().filter(in_alphabet).collect();
    BASE64_STANDARD.decode(text).map_err(|_| {
        ApiError::Invalid(Problem {
            kind: "value_error",
            location: vec![json!("body"), json!("state_vector_b64")],
            message: "expected base64".to_owned(),
        })
    })
}

async fn record(
    session: Session,
    Path(id): Path<DocumentId>,
    Body(body): Body<RecordRequest>,
) -> Created<SnapshotResponse> {
    let new = NewSnapshot {
        content: body.content,
        state_vector: decode_state_vector(&body.state_vector_b64)?,
        label: body.label,
    };
    created(
        session
            .cases
            .snapshots
            .record(&session.caller, &id, new)
            .await?,
    )
}

async fn list_snapshots(
    session: Session,
    Path(id): Path<DocumentId>,
) -> Reply<Vec<SnapshotResponse>> {
    list(session.cases.snapshots.list(&session.caller, &id).await?)
}

#[derive(Deserialize)]
struct DiffQuery {
    from: SnapshotId,
    /// The current document if left out.
    to: Option<String>,
}

response!(DiffResponse from BlockDiff {
    added: Vec<Value>,
    removed: Vec<Value>,
    modified: Vec<Value>,
});

async fn diff(
    session: Session,
    Path(id): Path<DocumentId>,
    Params(query): Params<DiffQuery>,
) -> Reply<DiffResponse> {
    let to: Option<SnapshotId> = optional_id(query.to);
    let snapshots = &session.cases.snapshots;
    let changes = snapshots.diff(&session.caller, &id, &query.from, to.as_ref());
    reply(changes.await?)
}

#[derive(Deserialize)]
struct RenameRequest {
    label: Option<String>,
}

async fn rename(
    session: Session,
    Path((id, snapshot)): Path<(DocumentId, SnapshotId)>,
    Body(body): Body<RenameRequest>,
) -> Reply<SnapshotResponse> {
    let snapshots = &session.cases.snapshots;
    let label = body.label.as_deref();
    let renamed = snapshots.rename(&session.caller, &id, &snapshot, label);
    reply(renamed.await?)
}

async fn restore(
    session: Session,
    Path((id, snapshot)): Path<(DocumentId, SnapshotId)>,
) -> Reply<SnapshotDetailResponse> {
    let snapshots = &session.cases.snapshots;
    reply(snapshots.restore(&session.caller, &id, &snapshot).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_vectors_may_contain_line_breaks() {
        assert_eq!(decode_state_vector("c3\nY=").unwrap(), b"sv");
        assert_eq!(decode_state_vector("").unwrap(), b"");
        assert!(decode_state_vector("c3Y").is_err());
    }
}
