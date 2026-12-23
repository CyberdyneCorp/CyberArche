//! Reconciliation behind snapshot restore, and single-block edits.
#![allow(clippy::unwrap_used)]

use cyberarche_application::ports::crdt::CrdtEngine;
use cyberarche_crdt::YrsEngine;
use cyberarche_domain::DomainError;
use serde_json::{Value, json};

const ENGINE: YrsEngine = YrsEngine;

fn block(id: &str, text: &str) -> Value {
    json!({"id": id, "type": "paragraph", "data": {"text": text}})
}

fn state_with(blocks: &[Value]) -> Vec<u8> {
    ENGINE.append_blocks(&[], blocks).unwrap()
}

fn read(state: &[u8]) -> Vec<Value> {
    ENGINE.read_blocks(&[state]).unwrap()
}

fn after(state: &[u8], update: &[u8]) -> Vec<Value> {
    read(&ENGINE.merge(&[state, update]).unwrap())
}

fn ids(blocks: &[Value]) -> Vec<&str> {
    blocks
        .iter()
        .map(|block| block["id"].as_str().unwrap())
        .collect()
}

fn assert_not_found(result: Result<Vec<u8>, cyberarche_application::AppError>) {
    let error = result.unwrap_err();
    assert!(
        matches!(error.domain(), Some(DomainError::NotFound(_))),
        "{error:?}"
    );
}

#[test]
fn replace_inserts_deletes_and_merges() {
    let state = state_with(&[block("b1", "one"), block("b2", "two")]);
    let wanted = [block("b1", "restored"), block("b3", "three")];
    let update = ENGINE.replace_blocks(&state, &wanted).unwrap();
    assert_eq!(after(&state, &update), wanted);
}

#[test]
fn surviving_blocks_keep_their_identity_and_extra_data() {
    let rich = json!({"id": "b1", "type": "paragraph", "data": {"text": "hi", "scene": {"x": 1}}});
    let state = state_with(&[rich]);
    let update = ENGINE
        .replace_blocks(&state, &[block("b1", "restored")])
        .unwrap();
    let result = after(&state, &update);
    assert_eq!(ids(&result), ["b1"]);
    assert_eq!(
        result[0]["data"],
        json!({"text": "restored", "scene": {"x": 1}})
    );
}

#[test]
fn replace_reorders_to_match_the_snapshot() {
    let state = state_with(&[block("b1", ""), block("b2", ""), block("b3", "")]);
    let wanted = [block("b3", ""), block("b1", ""), block("b2", "")];
    let update = ENGINE.replace_blocks(&state, &wanted).unwrap();
    assert_eq!(after(&state, &update), wanted);
}

#[test]
fn type_change_replaces_wholesale_rather_than_merging() {
    let state = state_with(&[json!({"id": "b1", "type": "table", "data": {"rows": [[1]]}})]);
    let wanted = [block("b1", "now a paragraph")];
    let update = ENGINE.replace_blocks(&state, &wanted).unwrap();
    assert_eq!(after(&state, &update), wanted);
}

#[test]
fn replacing_with_identical_blocks_is_an_empty_update() {
    let blocks = [block("b1", "one"), block("b2", "two")];
    let state = state_with(&blocks);
    let update = ENGINE.replace_blocks(&state, &blocks).unwrap();
    assert!(ENGINE.is_empty(&update), "{update:?}");
    assert_eq!(after(&state, &update), blocks);
}

#[test]
fn whole_floats_equal_integers_when_replacing() {
    let state = state_with(&[json!({"id": "b1", "type": "heading", "data": {"level": 1}})]);
    let snapshot = json!({"id": "b1", "type": "heading", "data": {"level": 1.0}});
    assert!(ENGINE.is_empty(&ENGINE.replace_blocks(&state, &[snapshot]).unwrap()));
}

#[test]
fn is_empty_distinguishes_a_real_update() {
    let state = state_with(&[block("b1", "one")]);
    assert!(
        !ENGINE.is_empty(
            &ENGINE
                .replace_blocks(&state, &[block("b1", "two")])
                .unwrap()
        )
    );
    assert!(!ENGINE.is_empty(&ENGINE.replace_blocks(&state, &[]).unwrap()));
}

#[test]
fn replace_onto_an_empty_document() {
    let update = ENGINE.replace_blocks(&[], &[block("b1", "hello")]).unwrap();
    assert_eq!(ids(&after(&[], &update)), ["b1"]);
}

#[test]
fn replace_to_empty_clears_the_body() {
    let state = state_with(&[block("b1", ""), block("b2", "")]);
    let update = ENGINE.replace_blocks(&state, &[]).unwrap();
    assert!(after(&state, &update).is_empty());
}

#[test]
fn no_op_replace_is_empty_even_when_the_document_has_tombstones() {
    let state = state_with(&[block("b1", "one"), block("b2", "two")]);
    let deletion = ENGINE.delete_block(&state, "b2").unwrap();
    let state = ENGINE.merge(&[&state, &deletion]).unwrap();
    let update = ENGINE
        .replace_blocks(&state, &[block("b1", "one")])
        .unwrap();
    assert!(ENGINE.is_empty(&update), "{update:?}");
    assert_eq!(ids(&after(&state, &update)), ["b1"]);
}

#[test]
fn blocks_without_an_id_are_inserted_not_matched() {
    let state = state_with(&[block("b1", "one")]);
    let anonymous = [json!({"type": "paragraph", "data": {"text": "x"}})];
    let update = ENGINE.replace_blocks(&state, &anonymous).unwrap();
    assert_eq!(after(&state, &update), anonymous);
}

#[test]
fn insert_blocks_after_places_them_at_the_position() {
    let state = state_with(&[block("b1", "one"), block("b2", "two")]);
    let update = ENGINE
        .insert_blocks_after(&state, Some("b1"), &[block("mid", "x")])
        .unwrap();
    assert_eq!(ids(&after(&state, &update)), ["b1", "mid", "b2"]);
}

#[test]
fn insert_blocks_after_none_appends() {
    let state = state_with(&[block("b1", "one")]);
    let update = ENGINE
        .insert_blocks_after(&state, None, &[block("b2", "two")])
        .unwrap();
    assert_eq!(ids(&after(&state, &update)), ["b1", "b2"]);
}

#[test]
fn insert_blocks_after_unknown_id_raises() {
    let state = state_with(&[block("b1", "one")]);
    assert_not_found(ENGINE.insert_blocks_after(&state, Some("ghost"), &[block("b2", "")]));
}

#[test]
fn replace_block_swaps_type_and_data_keeping_the_id() {
    let state = state_with(&[block("b1", "plain")]);
    let heading =
        json!({"id": "ignored", "type": "heading", "data": {"text": "Title", "level": 1}});
    let update = ENGINE.replace_block(&state, "b1", &heading).unwrap();
    let expected = json!({"id": "b1", "type": "heading", "data": {"text": "Title", "level": 1}});
    assert_eq!(after(&state, &update), [expected]);
}

#[test]
fn replace_block_unknown_id_raises() {
    let state = state_with(&[block("b1", "one")]);
    assert_not_found(ENGINE.replace_block(&state, "ghost", &block("x", "y")));
    assert_not_found(ENGINE.update_block(&state, "ghost", &json!({})));
    assert_not_found(ENGINE.delete_block(&state, "ghost"));
}

#[test]
fn diff_brings_a_peer_up_to_date() {
    let old = state_with(&[block("b1", "one")]);
    let update = ENGINE.append_blocks(&old, &[block("b2", "two")]).unwrap();
    let new = ENGINE.merge(&[&old, &update]).unwrap();
    let missing = ENGINE
        .diff(&new, &ENGINE.state_vector(&old).unwrap())
        .unwrap();
    assert!(missing.len() < new.len());
    assert_eq!(ids(&after(&old, &missing)), ["b1", "b2"]);
}

#[test]
fn an_update_that_arrives_early_survives_a_merge() {
    let first = state_with(&[block("b1", "one")]);
    let second = ENGINE.append_blocks(&first, &[block("b2", "two")]).unwrap();
    let compacted = ENGINE.merge(&[&second]).unwrap();
    assert_eq!(ids(&after(&compacted, &first)), ["b1", "b2"]);
}

#[test]
fn invalid_data_is_an_error() {
    assert!(ENGINE.merge(&[b"\x05garbage"]).is_err());
    assert!(ENGINE.diff(&[], b"\xff").is_err());
    assert!(ENGINE.append_blocks(&[], &[json!("not a block")]).is_err());
}
