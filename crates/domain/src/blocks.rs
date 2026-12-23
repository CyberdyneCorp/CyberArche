//! Block types (document-model spec). The live block tree is in the document
//! CRDT; a new block type is added by registering it here.

use crate::error::{DomainError, DomainResult};
use crate::pyvalue::str_repr;

pub const BLOCK_TYPES: [&str; 20] = [
    "paragraph",
    "heading",
    "bulleted_list",
    "numbered_list",
    "todo",
    "callout",
    "quote",
    "divider",
    "code",
    "table",
    "latex",
    "mermaid",
    "whiteboard",
    "excalidraw",
    "database",
    "collection_view",
    "image",
    "file",
    "embed",
    "ai_block",
];

pub fn validate_block_type(block_type: &str) -> DomainResult<&str> {
    if BLOCK_TYPES.contains(&block_type) {
        return Ok(block_type);
    }
    Err(DomainError::validation(format!(
        "unknown block type: {}",
        str_repr(block_type)
    )))
}
