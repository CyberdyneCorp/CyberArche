use super::table::Table;
use crate::error::{AppError, AppResult};
use crate::ports::bus::{PeerBus, SUBSCRIPTION_CAPACITY, Subscription};
use crate::ports::crdt::{LoggedUpdate, UpdateLog};
use crate::ports::inferred_links::{InferredLinkRecord, InferredLinkRepository};
use crate::ports::repositories::SnapshotRepository;
use crate::ports::storage::{Blob, BlobStorage};
use crate::ports::telemetry::Clock;
use crate::ports::templates::TemplateRepository;
use async_trait::async_trait;
use cyberarche_domain::ids::{DocumentId, SnapshotId, TemplateId, TenantId, WorkspaceId};
use cyberarche_domain::snapshots::Snapshot;
use cyberarche_domain::templates::Template;
use parking_lot::Mutex;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Default)]
pub struct MemorySnapshots(Table<SnapshotId, Snapshot>);

#[async_trait]
impl SnapshotRepository for MemorySnapshots {
    async fn add(&self, snapshot: &Snapshot) -> AppResult<()> {
        self.0.put(snapshot.id.clone(), snapshot.clone());
        Ok(())
    }

    async fn get(&self, document: &DocumentId, id: &SnapshotId) -> AppResult<Option<Snapshot>> {
        Ok(self
            .0
            .get(id)
            .filter(|snapshot| snapshot.document_id == *document))
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<Snapshot>> {
        let mut snapshots = self.0.select(|snapshot| snapshot.document_id == *document);
        snapshots.sort_by_key(|snapshot| snapshot.seq);
        Ok(snapshots)
    }

    async fn latest(&self, document: &DocumentId) -> AppResult<Option<Snapshot>> {
        Ok(self.list_for_document(document).await?.pop())
    }

    async fn set_label(
        &self,
        document: &DocumentId,
        id: &SnapshotId,
        label: Option<&str>,
    ) -> AppResult<Snapshot> {
        let snapshot = self.get(document, id).await?;
        let snapshot = snapshot.ok_or_else(|| AppError::not_found("snapshot not found"))?;
        let labelled = Snapshot {
            label: label.map(str::to_owned),
            ..snapshot
        };
        self.add(&labelled).await?;
        Ok(labelled)
    }
}

#[derive(Default)]
struct Log {
    last_seq: i64,
    updates: HashMap<DocumentId, Vec<LoggedUpdate>>,
}

impl Log {
    fn entry(
        &mut self,
        document: &DocumentId,
        update: &[u8],
        origin: Option<&str>,
        clock: &dyn Clock,
    ) -> LoggedUpdate {
        self.last_seq += 1;
        LoggedUpdate {
            seq: self.last_seq,
            document_id: document.clone(),
            update: update.to_vec(),
            origin: origin.map(str::to_owned),
            created_at: clock.now(),
        }
    }
}

pub struct MemoryUpdateLog {
    clock: Arc<dyn Clock>,
    log: Mutex<Log>,
}

impl MemoryUpdateLog {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            log: Mutex::default(),
        }
    }
}

#[async_trait]
impl UpdateLog for MemoryUpdateLog {
    async fn append(
        &self,
        document: &DocumentId,
        update: &[u8],
        origin: Option<&str>,
    ) -> AppResult<LoggedUpdate> {
        let mut log = self.log.lock();
        let entry = log.entry(document, update, origin, &*self.clock);
        log.updates
            .entry(document.clone())
            .or_default()
            .push(entry.clone());
        Ok(entry)
    }

    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<LoggedUpdate>> {
        Ok(self
            .log
            .lock()
            .updates
            .get(document)
            .cloned()
            .unwrap_or_default())
    }

    async fn count(&self, document: &DocumentId) -> AppResult<usize> {
        Ok(self.log.lock().updates.get(document).map_or(0, Vec::len))
    }

    async fn replace_with(
        &self,
        document: &DocumentId,
        merged: &[u8],
        up_to_seq: i64,
    ) -> AppResult<()> {
        let mut log = self.log.lock();
        let compacted = log.entry(document, merged, Some("compaction"), &*self.clock);
        let updates = log.updates.entry(document.clone()).or_default();
        updates.retain(|update| update.seq > up_to_seq);
        updates.insert(0, compacted);
        Ok(())
    }
}

type Subscribers = Vec<mpsc::Sender<Arc<[u8]>>>;

/// Connects subscribers within one process. Sharing it between several
/// application instances stands in for a broker.
#[derive(Default)]
pub struct MemoryBus(Mutex<HashMap<String, Subscribers>>);

#[async_trait]
impl PeerBus for MemoryBus {
    async fn publish(&self, channel: &str, message: &[u8]) -> AppResult<()> {
        let message: Arc<[u8]> = message.into();
        let mut channels = self.0.lock();
        if let Some(subscribers) = channels.get_mut(channel) {
            subscribers.retain(|subscriber| subscriber.try_send(message.clone()).is_ok());
            if subscribers.is_empty() {
                channels.remove(channel);
            }
        }
        Ok(())
    }

    async fn subscribe(&self, channel: &str) -> AppResult<Subscription> {
        let (sender, receiver) = mpsc::channel(SUBSCRIPTION_CAPACITY);
        self.0
            .lock()
            .entry(channel.to_owned())
            .or_default()
            .push(sender);
        Ok(receiver)
    }
}

#[derive(Debug, Default)]
pub struct MemoryBlobs(Table<String, Blob>);

#[async_trait]
impl BlobStorage for MemoryBlobs {
    async fn put(&self, blob: Blob) -> AppResult<()> {
        self.0.put(blob.key.clone(), blob);
        Ok(())
    }

    async fn get(&self, key: &str) -> AppResult<Option<Blob>> {
        Ok(self.0.get(&key.to_owned()))
    }

    async fn delete(&self, key: &str) -> AppResult<()> {
        self.0.remove(&key.to_owned());
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryTemplates(Table<TemplateId, Template>);

#[async_trait]
impl TemplateRepository for MemoryTemplates {
    async fn add(&self, template: &Template) -> AppResult<()> {
        self.0.put(template.id.clone(), template.clone());
        Ok(())
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Template>> {
        let mut templates = self
            .0
            .select(|t| t.tenant_id == *tenant && t.workspace_id == *workspace);
        templates.sort_by_key(|template| Reverse(template.created_at));
        Ok(templates)
    }

    async fn get(&self, tenant: &TenantId, id: &TemplateId) -> AppResult<Option<Template>> {
        Ok(self
            .0
            .get(id)
            .filter(|template| template.tenant_id == *tenant))
    }

    async fn delete(&self, tenant: &TenantId, id: &TemplateId) -> AppResult<()> {
        self.0
            .retain(|template| template.id != *id || template.tenant_id != *tenant);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryInferredLinks(Table<(TenantId, DocumentId), InferredLinkRecord>);

#[async_trait]
impl InferredLinkRepository for MemoryInferredLinks {
    async fn get_many(
        &self,
        tenant: &TenantId,
        sources: &[DocumentId],
    ) -> AppResult<HashMap<DocumentId, InferredLinkRecord>> {
        let record = |id: &DocumentId| {
            self.0
                .get(&(tenant.clone(), id.clone()))
                .map(|record| (id.clone(), record))
        };
        Ok(sources.iter().filter_map(record).collect())
    }

    async fn put(&self, tenant: &TenantId, record: &InferredLinkRecord) -> AppResult<()> {
        self.0.put(
            (tenant.clone(), record.source_document_id.clone()),
            record.clone(),
        );
        Ok(())
    }
}
