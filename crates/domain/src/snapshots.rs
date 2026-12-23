//! Immutable document snapshots (document-model and version-history specs).

use crate::ids::{DocumentId, SnapshotId, UserId};
use crate::pyvalue::py_eq;
use chrono::{DateTime, Utc};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

/// The block tree as JSON plus the CRDT state vector, so a document can be read,
/// indexed and restored without a live session.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub id: SnapshotId,
    pub document_id: DocumentId,
    pub seq: i64,
    pub content: Map<String, Value>,
    pub state_vector: Vec<u8>,
    pub created_at: DateTime<Utc>,
    /// Set when a restore produced this snapshot.
    pub restored_from: Option<SnapshotId>,
    pub created_by: Option<UserId>,
    pub label: Option<String>,
}

/// Block changes between two trees. `modified` items are `{id, before, after}`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockDiff {
    pub added: Vec<Value>,
    pub removed: Vec<Value>,
    pub modified: Vec<Value>,
}

/// Best-effort plain text of a block, for readable diffs.
fn block_text(block: &Value) -> &str {
    let text = |key| {
        block
            .get("data")
            .and_then(|data| data.get(key))
            .and_then(Value::as_str)
    };
    ["text", "source", "caption", "url"]
        .into_iter()
        .find_map(text)
        .unwrap_or("")
}

fn block_id(block: &Value) -> String {
    block.get("id").unwrap_or(&Value::Null).to_string()
}

/// Matches blocks by id. A block is modified when its `data` differs.
pub fn diff_blocks(old: &[Value], new: &[Value]) -> BlockDiff {
    let by_id = |blocks: &'_ [Value]| -> IndexMap<String, Value> {
        blocks
            .iter()
            .map(|block| (block_id(block), block.clone()))
            .collect()
    };
    let (old_by_id, new_by_id) = (by_id(old), by_id(new));
    let missing_from = |blocks: &[Value], other: &IndexMap<String, Value>| -> Vec<Value> {
        blocks
            .iter()
            .filter(|block| !other.contains_key(&block_id(block)))
            .cloned()
            .collect()
    };
    let data = |block: &Value| block.get("data").cloned().unwrap_or(Value::Null);
    let modified = new_by_id
        .iter()
        .filter_map(|(id, after)| old_by_id.get(id).map(|before| (before, after)))
        .filter(|(before, after)| !py_eq(&data(before), &data(after)))
        .map(|(before, after)| {
            json!({
                "id": after.get("id"),
                "before": block_text(before),
                "after": block_text(after),
            })
        })
        .collect();
    BlockDiff {
        added: missing_from(new, &old_by_id),
        removed: missing_from(old, &new_by_id),
        modified,
    }
}
