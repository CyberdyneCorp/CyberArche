//! Live document content (realtime-collaboration spec). Permissions are checked
//! here, so the WebSocket relay enforces the same rules as HTTP and MCP.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::bus::PeerBus;
use crate::ports::crdt::{CrdtEngine, LoggedUpdate, UpdateLog};
use crate::ports::repositories::{DocumentRepository, SnapshotRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::snapshots::Snapshot;
use serde_json::{Map, Value};
use std::sync::Arc;

/// A log this long is merged into one update. Each merge also records a snapshot,
/// so documents get snapshots in proportion to how much they are edited.
pub const COMPACTION_THRESHOLD: usize = 200;

/// The bus channel with every accepted update of a document, whatever its source.
/// Applying an update twice is harmless.
pub fn updates_channel(document: &DocumentId) -> String {
    format!("cyberarche:doc-updates:{document}")
}

/// The bus channel for what is not an update: frames that clients pass on to each
/// other, and notices of the service. A message is the id of the connection it
/// comes from, in `ORIGIN_BYTES`, and then a frame, which starts with its type.
pub fn peer_channel(document: &DocumentId) -> String {
    format!("cyberarche:doc:{document}")
}

pub const ORIGIN_BYTES: usize = 16;
/// The type of a frame with JSON that clients get as text. Only used between
/// replicas.
pub const FRAME_CONTROL: u8 = 0x02;
/// Belongs to no connection, so everyone gets the frame.
const FROM_SERVICE: [u8; ORIGIN_BYTES] = [0; ORIGIN_BYTES];

/// What someone gets who opens a document to work on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    pub workspace: WorkspaceId,
    pub role: Role,
    /// The current state of the document as one update.
    pub state: Vec<u8>,
}

pub struct RealtimeUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub update_log: Arc<dyn UpdateLog>,
    pub engine: Arc<dyn CrdtEngine>,
    pub access: AccessControl,
    pub snapshots: Arc<dyn SnapshotRepository>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub bus: Arc<dyn PeerBus>,
}

fn as_slices(updates: &[LoggedUpdate]) -> Vec<&[u8]> {
    updates
        .iter()
        .map(|update| update.update.as_slice())
        .collect()
}

impl RealtimeUseCases {
    /// This and everything over an open connection use no remembered decision.
    pub async fn join(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Joined> {
        let document = self.live(caller, id).await?;
        Ok(Joined {
            role: self.known_role(caller, &document).await?,
            state: self.stored_state(id).await?,
            workspace: document.workspace_id,
        })
    }

    /// The caller's role now, for connections that stay open. Fails when they may no
    /// longer view the document, and when the role is not known for certain: the client
    /// would take a lower one for a change.
    pub async fn check_access(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Role> {
        let document = self.live(caller, id).await?;
        self.known_role(caller, &document).await
    }

    async fn known_role(&self, caller: &CallerContext, document: &Document) -> AppResult<Role> {
        self.access
            .current()
            .require_known_role(caller, document, Role::Viewer)
            .await
    }

    pub async fn can_edit(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<bool> {
        let document = self.live(caller, id).await?;
        let level = self.access.document_level(caller, &document).await?;
        level.require(Role::Viewer, "document")?;
        level.reaches(Role::Editor)
    }

    /// Stores and broadcasts an update. `origin` attributes it, for example to
    /// "agent:<user>"; the caller must always be an editor.
    pub async fn apply(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        update: &[u8],
        origin: Option<&str>,
    ) -> AppResult<()> {
        let document = self.live(caller, id).await?;
        self.access
            .current()
            .require_document(caller, &document, Role::Editor)
            .await?;
        // A stored update that cannot be read would make the document unusable.
        let readable = self.engine.merge(&[update]);
        readable.map_err(|_| AppError::validation("invalid document update"))?;
        let origin = origin.unwrap_or(caller.user_id.as_str());
        self.update_log.append(id, update, Some(origin)).await?;
        self.bus.publish(&updates_channel(id), update).await?;
        self.compact_if_long(id).await
    }

    pub async fn current_state(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<u8>> {
        self.require(caller, id, Role::Viewer).await?;
        self.stored_state(id).await
    }

    pub async fn read_blocks(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<Value>> {
        self.require(caller, id, Role::Viewer).await?;
        self.stored_blocks(id).await
    }

    /// The blocks without an access check, for use cases that have made it.
    pub(crate) async fn stored_blocks(&self, id: &DocumentId) -> AppResult<Vec<Value>> {
        let updates = self.update_log.list_for_document(id).await?;
        self.engine.read_blocks(&as_slices(&updates))
    }

    /// Sends a notice to every client that has the document open.
    pub(crate) async fn notify_clients(&self, id: &DocumentId, notice: &Value) -> AppResult<()> {
        let notice = notice.to_string();
        let message = [&FROM_SERVICE, &[FRAME_CONTROL][..], notice.as_bytes()].concat();
        self.bus.publish(&peer_channel(id), &message).await
    }

    async fn stored_state(&self, id: &DocumentId) -> AppResult<Vec<u8>> {
        let updates = self.update_log.list_for_document(id).await?;
        self.engine.merge(&as_slices(&updates))
    }

    async fn compact_if_long(&self, id: &DocumentId) -> AppResult<()> {
        if self.update_log.count(id).await? < COMPACTION_THRESHOLD {
            return Ok(());
        }
        let updates = self.update_log.list_for_document(id).await?;
        let Some(last) = updates.last() else {
            return Ok(());
        };
        let merged = self.engine.merge(&as_slices(&updates))?;
        self.update_log.replace_with(id, &merged, last.seq).await?;
        self.record_snapshot(id, &merged).await
    }

    async fn record_snapshot(&self, id: &DocumentId, state: &[u8]) -> AppResult<()> {
        let latest = self.snapshots.latest(id).await?;
        let blocks = Value::Array(self.engine.read_blocks(&[state])?);
        self.snapshots
            .add(&Snapshot {
                id: self.ids.new_id().into(),
                document_id: id.clone(),
                seq: latest.map_or(1, |latest| latest.seq + 1),
                content: Map::from_iter([("blocks".to_owned(), blocks)]),
                state_vector: self.engine.state_vector(state)?,
                created_at: self.clock.now(),
                restored_from: None,
                created_by: None,
                label: None,
            })
            .await
    }

    async fn require(&self, caller: &CallerContext, id: &DocumentId, role: Role) -> AppResult<()> {
        let document = self.live(caller, id).await?;
        self.access
            .require_document(caller, &document, role)
            .await?;
        Ok(())
    }

    async fn live(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        document
            .filter(|document| !document.trashed)
            .ok_or_else(|| AppError::not_found("document not found"))
    }
}
