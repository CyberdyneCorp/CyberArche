//! `CrdtEngine` over yrs.
//!
//! The web editor and this engine share one convention: the Yjs document has a
//! root array "blocks", and each block is a map with `id`, `type` and `data`.

mod value;

use cyberarche_application::ports::crdt::CrdtEngine;
use cyberarche_application::{AppError, AppResult};
use serde_json::Value;
use value::{from_any, to_any};
use yrs::types::ToJson;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, Array, ArrayRef, Doc, Map, MapPrelim, MapRef, Out, ReadTxn, StateVector, Transact,
    TransactionMut, Update,
};

const BLOCKS: &str = "blocks";

/// The Yjs encoding of an update with no changes.
const EMPTY_UPDATE: [u8; 2] = [0, 0];

#[derive(Debug, Clone, Copy, Default)]
pub struct YrsEngine;

fn invalid(error: impl std::error::Error + Send + Sync + 'static) -> AppError {
    anyhow::Error::new(error)
        .context("invalid CRDT data")
        .into()
}

fn load(updates: &[&[u8]]) -> AppResult<Doc> {
    let doc = Doc::new();
    let mut txn = doc.transact_mut();
    for update in updates.iter().filter(|update| !update.is_empty()) {
        let update = Update::decode_v1(update).map_err(invalid)?;
        txn.apply_update(update).map_err(invalid)?;
    }
    drop(txn);
    Ok(doc)
}

/// Loads `state`, changes its blocks, and returns only that change.
fn edit(
    state: &[u8],
    change: impl FnOnce(&mut Blocks<'_, '_>) -> AppResult<()>,
) -> AppResult<Vec<u8>> {
    let doc = load(&[state])?;
    let array = doc.get_or_insert_array(BLOCKS);
    let mut txn = doc.transact_mut();
    let ids = array
        .iter(&txn)
        .map(|item| field(&txn, &item, "id"))
        .collect();
    change(&mut Blocks {
        array,
        ids,
        txn: &mut txn,
    })?;
    Ok(txn.encode_update_v1())
}

fn field(txn: &impl ReadTxn, item: &Out, key: &str) -> Option<Any> {
    match item {
        Out::YMap(map) => map.get(txn, key).map(|value| value.to_json(txn)),
        _ => None,
    }
}

/// The blocks array, with the block ids kept beside it so that finding a block
/// does not walk the CRDT each time.
struct Blocks<'t, 'd> {
    array: ArrayRef,
    ids: Vec<Option<Any>>,
    txn: &'t mut TransactionMut<'d>,
}

impl Blocks<'_, '_> {
    fn find(&self, id: &Any) -> Option<usize> {
        self.ids.iter().position(|known| known.as_ref() == Some(id))
    }

    fn require(&self, id: &str) -> AppResult<usize> {
        self.find(&Any::from(id))
            .ok_or_else(|| AppError::not_found(&format!("block not found: {id}")))
    }

    fn map(&self, index: usize) -> Option<MapRef> {
        match self.array.get(self.txn, as_u32(index)) {
            Some(Out::YMap(map)) => Some(map),
            _ => None,
        }
    }

    fn field(&self, index: usize, key: &str) -> Option<Any> {
        self.map(index)?
            .get(self.txn, key)
            .map(|value| value.to_json(self.txn))
    }

    fn insert(&mut self, index: usize, fields: Vec<(String, Any)>) {
        let index = index.min(self.ids.len());
        let id = fields
            .iter()
            .find(|(key, _)| key == "id")
            .map(|(_, id)| id.clone());
        let map = self
            .array
            .insert(self.txn, as_u32(index), MapPrelim::default());
        for (key, value) in fields {
            map.insert(self.txn, key, value);
        }
        self.ids.insert(index, id);
    }

    fn remove(&mut self, index: usize) {
        self.array.remove(self.txn, as_u32(index));
        self.ids.remove(index);
    }

    /// Merges `data` into the block's data, so that changing its text keeps, for
    /// example, a whiteboard scene. Writes nothing when nothing changes.
    fn merge_data(&mut self, index: usize, data: Option<&Value>) {
        let Some(map) = self.map(index) else { return };
        let current = self.field(index, "data");
        let mut merged = match &current {
            Some(Any::Map(data)) => data.as_ref().clone(),
            _ => Default::default(),
        };
        if let Some(Value::Object(data)) = data {
            merged.extend(data.iter().map(|(key, value)| (key.clone(), to_any(value))));
        }
        let merged = Any::from(merged);
        if current.as_ref() != Some(&merged) {
            map.insert(self.txn, "data", merged);
        }
    }

    fn move_to(&mut self, from: usize, to: usize) {
        let Some(map) = self.map(from) else { return };
        let fields = match map.to_json(self.txn) {
            Any::Map(fields) => fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            _ => Vec::new(),
        };
        self.remove(from);
        self.insert(to, fields);
    }
}

fn as_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn fields(block: &Value) -> AppResult<Vec<(String, Any)>> {
    let block = block
        .as_object()
        .ok_or_else(|| AppError::validation("a block must be an object"))?;
    Ok(block
        .iter()
        .map(|(key, value)| (key.clone(), to_any(value)))
        .collect())
}

/// A block's id. A missing or null id cannot be matched.
fn id_of(block: &Value) -> Option<Any> {
    block.get("id").filter(|id| !id.is_null()).map(to_any)
}

/// Removes blocks that are not wanted or whose type changed. Merging the data of
/// two different types would make no sense.
fn drop_stale(blocks: &mut Blocks<'_, '_>, wanted: &[Value]) {
    let type_of = |id: &Any| {
        let same_id = |block: &&Value| id_of(block).as_ref() == Some(id);
        wanted
            .iter()
            .rev()
            .find(same_id)
            .map(|block| block.get("type").map(to_any))
    };
    for index in (0..blocks.ids.len()).rev() {
        let expected = blocks.ids[index].as_ref().and_then(type_of);
        if expected != Some(blocks.field(index, "type")) {
            blocks.remove(index);
        }
    }
}

impl CrdtEngine for YrsEngine {
    fn merge(&self, updates: &[&[u8]]) -> AppResult<Vec<u8>> {
        self.diff_of(updates, &StateVector::default())
    }

    fn state_vector(&self, state: &[u8]) -> AppResult<Vec<u8>> {
        Ok(load(&[state])?.transact().state_vector().encode_v1())
    }

    fn diff(&self, state: &[u8], state_vector: &[u8]) -> AppResult<Vec<u8>> {
        let known = if state_vector.is_empty() {
            StateVector::default()
        } else {
            StateVector::decode_v1(state_vector).map_err(invalid)?
        };
        self.diff_of(&[state], &known)
    }

    fn read_blocks(&self, updates: &[&[u8]]) -> AppResult<Vec<Value>> {
        let doc = load(updates)?;
        let array = doc.get_or_insert_array(BLOCKS);
        let txn = doc.transact();
        Ok(array
            .iter(&txn)
            .map(|item| from_any(&item.to_json(&txn)))
            .collect())
    }

    fn append_blocks(&self, state: &[u8], blocks: &[Value]) -> AppResult<Vec<u8>> {
        self.insert_blocks_after(state, None, blocks)
    }

    fn insert_blocks_after(
        &self,
        state: &[u8],
        after: Option<&str>,
        new: &[Value],
    ) -> AppResult<Vec<u8>> {
        edit(state, |blocks| {
            let start = match after {
                Some(id) => blocks.require(id)? + 1,
                None => blocks.ids.len(),
            };
            for (offset, block) in new.iter().enumerate() {
                blocks.insert(start + offset, fields(block)?);
            }
            Ok(())
        })
    }

    fn update_block(&self, state: &[u8], id: &str, data: &Value) -> AppResult<Vec<u8>> {
        edit(state, |blocks| {
            let index = blocks.require(id)?;
            blocks.merge_data(index, Some(data));
            Ok(())
        })
    }

    fn replace_block(&self, state: &[u8], id: &str, block: &Value) -> AppResult<Vec<u8>> {
        edit(state, |blocks| {
            let index = blocks.require(id)?;
            let mut replacement = fields(block)?;
            replacement.retain(|(key, _)| key != "id");
            replacement.push(("id".to_owned(), Any::from(id)));
            blocks.remove(index);
            blocks.insert(index, replacement);
            Ok(())
        })
    }

    fn delete_block(&self, state: &[u8], id: &str) -> AppResult<Vec<u8>> {
        edit(state, |blocks| {
            let index = blocks.require(id)?;
            blocks.remove(index);
            Ok(())
        })
    }

    fn replace_blocks(&self, state: &[u8], wanted: &[Value]) -> AppResult<Vec<u8>> {
        edit(state, |blocks| {
            drop_stale(blocks, wanted);
            for (position, block) in wanted.iter().enumerate() {
                let new = fields(block)?;
                let Some(index) = id_of(block).and_then(|id| blocks.find(&id)) else {
                    blocks.insert(position, new);
                    continue;
                };
                blocks.merge_data(index, block.get("data"));
                if index != position {
                    blocks.move_to(index, position);
                }
            }
            Ok(())
        })
    }

    fn is_empty(&self, update: &[u8]) -> bool {
        update == EMPTY_UPDATE
    }
}

impl YrsEngine {
    /// Updates still waiting for an earlier one are part of the result.
    fn diff_of(&self, updates: &[&[u8]], known: &StateVector) -> AppResult<Vec<u8>> {
        Ok(load(updates)?.transact().encode_state_as_update_v1(known))
    }
}
