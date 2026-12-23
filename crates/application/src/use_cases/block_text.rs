//! Plain text of document blocks, for links and search.

use cyberarche_domain::pyvalue::py_str;
use serde_json::Value;

/// The strings stored under `keys`, then the header and cells of a table.
pub(super) fn block_texts(block: &Value, keys: &[&str]) -> Vec<String> {
    let Some(data) = block.get("data").and_then(Value::as_object) else {
        return Vec::new();
    };
    let list = |key: &str| {
        data.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let texts = keys
        .iter()
        .filter_map(|key| data.get(*key)?.as_str())
        .map(str::to_owned);
    let cells = list("rows").filter_map(Value::as_array).flatten();
    texts
        .chain(list("header").chain(cells).map(py_str))
        .collect()
}

/// The text of a whole document, one line per non-blank string.
pub(super) fn document_text(blocks: &[Value], keys: &[&str]) -> String {
    let texts = blocks.iter().flat_map(|block| block_texts(block, keys));
    texts
        .filter(|text| !text.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
