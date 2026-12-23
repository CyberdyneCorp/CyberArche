//! CRDT ports (realtime-collaboration spec).
//!
//! The engine keeps no state: a document is its encoded updates, so any replica
//! can load, merge and compare it.

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::ids::DocumentId;
use serde_json::Value;

/// Methods that change a document return the update to apply and broadcast. They
/// fail with `NotFound` when the block they name is missing.
pub trait CrdtEngine: Send + Sync {
    /// Joins updates into one, keeping any that wait for an earlier update.
    fn merge(&self, updates: &[&[u8]]) -> AppResult<Vec<u8>>;
    fn state_vector(&self, state: &[u8]) -> AppResult<Vec<u8>>;
    /// The update that brings a peer at `state_vector` up to `state`.
    fn diff(&self, state: &[u8], state_vector: &[u8]) -> AppResult<Vec<u8>>;
    /// The document body after applying `updates` in order.
    fn read_blocks(&self, updates: &[&[u8]]) -> AppResult<Vec<Value>>;
    fn append_blocks(&self, state: &[u8], blocks: &[Value]) -> AppResult<Vec<u8>>;
    /// Inserts after a block, or at the end.
    fn insert_blocks_after(
        &self,
        state: &[u8],
        after: Option<&str>,
        blocks: &[Value],
    ) -> AppResult<Vec<u8>>;
    /// Merges `data` into a block's data, keeping the other keys.
    fn update_block(&self, state: &[u8], id: &str, data: &Value) -> AppResult<Vec<u8>>;
    /// Replaces a block's type and data. The id stays.
    fn replace_block(&self, state: &[u8], id: &str, block: &Value) -> AppResult<Vec<u8>>;
    fn delete_block(&self, state: &[u8], id: &str) -> AppResult<Vec<u8>>;
    /// Makes the body equal to `blocks`, matching blocks by id: comments stay
    /// anchored and concurrent edits merge. Blocks without an id are always
    /// inserted. The update is empty when the body already matches.
    fn replace_blocks(&self, state: &[u8], blocks: &[Value]) -> AppResult<Vec<u8>>;
    fn is_empty(&self, update: &[u8]) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedUpdate {
    pub seq: i64,
    pub document_id: DocumentId,
    pub update: Vec<u8>,
    pub origin: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// The persisted updates of each document.
#[async_trait]
pub trait UpdateLog: Send + Sync {
    async fn append(
        &self,
        document: &DocumentId,
        update: &[u8],
        origin: Option<&str>,
    ) -> AppResult<LoggedUpdate>;
    /// In the order they must be applied.
    async fn list_for_document(&self, document: &DocumentId) -> AppResult<Vec<LoggedUpdate>>;
    async fn count(&self, document: &DocumentId) -> AppResult<usize>;
    /// Replaces every update up to and including `up_to_seq` with `merged`.
    async fn replace_with(
        &self,
        document: &DocumentId,
        merged: &[u8],
        up_to_seq: i64,
    ) -> AppResult<()>;
}
