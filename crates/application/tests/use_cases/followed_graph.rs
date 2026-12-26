//! A relationship graph that follows the stored rows the way the relay makes it.

use crate::random_rows::deliver_changes;
use async_trait::async_trait;
use cyberarche_application::memory::{MemoryAccessChanges, MemoryRelationships, SequentialIds};
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipResult, Relationships,
};
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncState};
use cyberarche_domain::ids::UserId;
use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectRef, Permission, Relationship};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Is brought up to date before every check.
pub struct FollowedGraph {
    relay: Mutex<AccessSync>,
    graph: Arc<MemoryRelationships>,
    unanswered: parking_lot::Mutex<Vec<Permission>>,
}

impl FollowedGraph {
    pub fn new(rows: AccessRows, changes: MemoryAccessChanges, clock: Arc<dyn Clock>) -> Self {
        let graph = Arc::new(MemoryRelationships::default());
        let relay = AccessSync {
            changes: Arc::new(changes),
            rows,
            relationships: graph.clone(),
            clock,
            ids: Arc::new(SequentialIds::default()),
            state: SyncState::default(),
        };
        Self {
            relay: Mutex::new(relay),
            graph,
            unanswered: parking_lot::Mutex::default(),
        }
    }

    /// From now on there is no answer about these permissions, on anything.
    pub fn stop_answering(&self, permissions: &[Permission]) {
        *self.unanswered.lock() = permissions.to_vec();
    }
}

#[async_trait]
impl Relationships for FollowedGraph {
    async fn write(&self, _: &RelationshipBatch) -> RelationshipResult<()> {
        unreachable!("only the relay writes")
    }

    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>> {
        let relay = self.relay.lock().await;
        if self.graph.read_model().await?.is_none() {
            self.graph.write_model(access_model()).await?;
        }
        deliver_changes(&relay).await;
        let mut decisions = self.graph.check_bulk(user, checks).await?;
        let unanswered = self.unanswered.lock();
        for (check, decision) in checks.iter().zip(&mut decisions) {
            if unanswered.contains(&check.permission) {
                *decision = Decision::NoAnswer;
            }
        }
        Ok(decisions)
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        self.graph.of_object(object).await
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        self.graph.read_model().await
    }

    async fn write_model(&self, model: &RelationshipModel) -> RelationshipResult<()> {
        self.graph.write_model(model).await
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        self.graph.missing_scopes().await
    }
}
