//! Document versions (document-model and version-history specs).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::repositories::{DocumentRepository, SnapshotRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::realtime::RealtimeUseCases;
use cyberarche_domain::ids::{DocumentId, SnapshotId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::snapshots::{BlockDiff, Snapshot, diff_blocks};
use serde_json::{Map, Value};
use std::sync::Arc;

/// The content of a version to record.
#[derive(Debug, Clone, Default)]
pub struct NewSnapshot {
    pub content: Map<String, Value>,
    pub state_vector: Vec<u8>,
    pub label: Option<String>,
}

pub struct SnapshotUseCases {
    pub snapshots: Arc<dyn SnapshotRepository>,
    pub documents: Arc<dyn DocumentRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub realtime: Arc<RealtimeUseCases>,
}

/// The blocks of a snapshot. Clients may record any content, so a malformed one
/// is rejected here instead of being taken for an empty document.
fn blocks(snapshot: &Snapshot) -> AppResult<&[Value]> {
    match snapshot.content.get("blocks") {
        None => Ok(&[]),
        Some(Value::Array(blocks)) => Ok(blocks),
        Some(_) => Err(AppError::validation("snapshot blocks must be a list")),
    }
}

impl SnapshotUseCases {
    pub async fn record(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        new: NewSnapshot,
    ) -> AppResult<Snapshot> {
        self.require(caller, document, Role::Editor).await?;
        self.add(caller, document, new, None).await
    }

    async fn add(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        new: NewSnapshot,
        restored_from: Option<SnapshotId>,
    ) -> AppResult<Snapshot> {
        let latest = self.snapshots.latest(document).await?;
        let snapshot = Snapshot {
            id: self.ids.new_id().into(),
            document_id: document.clone(),
            seq: latest.map_or(1, |latest| latest.seq + 1),
            content: new.content,
            state_vector: new.state_vector,
            created_at: self.clock.now(),
            restored_from,
            created_by: Some(caller.user_id.clone()),
            label: new.label,
        };
        self.snapshots.add(&snapshot).await?;
        Ok(snapshot)
    }

    /// Names a version, or clears its name.
    pub async fn rename(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        id: &SnapshotId,
        label: Option<&str>,
    ) -> AppResult<Snapshot> {
        self.require(caller, document, Role::Editor).await?;
        self.snapshots.set_label(document, id, label).await
    }

    /// Compares a version with another one, or with the current content.
    pub async fn diff(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        from: &SnapshotId,
        to: Option<&SnapshotId>,
    ) -> AppResult<BlockDiff> {
        self.require(caller, document, Role::Viewer).await?;
        let source = self.snapshot(document, from).await?;
        if let Some(to) = to {
            let target = self.snapshot(document, to).await?;
            return Ok(diff_blocks(blocks(&source)?, blocks(&target)?));
        }
        let current = self.realtime.read_blocks(caller, document).await?;
        Ok(diff_blocks(blocks(&source)?, &current))
    }

    pub async fn list(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
    ) -> AppResult<Vec<Snapshot>> {
        self.require(caller, document, Role::Viewer).await?;
        self.snapshots.list_for_document(document).await
    }

    /// Makes a version current again and records that as a new version. The
    /// change is an ordinary CRDT update, so open editors receive it.
    pub async fn restore(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        id: &SnapshotId,
    ) -> AppResult<Snapshot> {
        self.require(caller, document, Role::Editor).await?;
        let source = self.snapshot(document, id).await?;
        let state = self.realtime.current_state(caller, document).await?;
        let engine = &self.realtime.engine;
        let update = engine.replace_blocks(&state, blocks(&source)?)?;
        if !engine.is_empty(&update) {
            let origin = format!("restore:{}", caller.user_id);
            self.realtime
                .apply(caller, document, &update, Some(&origin))
                .await?;
        }
        let Snapshot {
            id,
            content,
            state_vector,
            ..
        } = source;
        let new = NewSnapshot {
            content,
            state_vector,
            label: None,
        };
        self.add(caller, document, new, Some(id)).await
    }

    async fn snapshot(&self, document: &DocumentId, id: &SnapshotId) -> AppResult<Snapshot> {
        let snapshot = self.snapshots.get(document, id).await?;
        snapshot.ok_or_else(|| AppError::not_found("snapshot not found"))
    }

    /// Trashed documents keep their history readable.
    async fn require(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        role: Role,
    ) -> AppResult<()> {
        let document = self.documents.get(&caller.tenant_id, document).await?;
        let document = document.ok_or_else(|| AppError::not_found("document not found"))?;
        self.access
            .require_document(caller, &document, role)
            .await?;
        Ok(())
    }
}
