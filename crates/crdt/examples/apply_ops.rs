//! Reads one JSON operation per line and writes the resulting state and blocks.
//! `scripts/parity/crdt_parity.py` compares them with the Python engine.

use anyhow::{Context, Result, bail};
use cyberarche_application::ports::crdt::CrdtEngine;
use cyberarche_crdt::YrsEngine;
use serde_json::{Value, json};
use std::io::{BufRead, Write, stdin, stdout};

fn bytes(value: &Value) -> Result<Vec<u8>> {
    let text = value.as_str().context("hex text expected")?;
    let digit = |at: usize| u8::from_str_radix(&text[at..at + 2], 16);
    Ok((0..text.len())
        .step_by(2)
        .map(digit)
        .collect::<Result<_, _>>()?)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn run(case: &Value) -> Result<Value> {
    let state = bytes(&case["state"])?;
    let id = case["id"].as_str().unwrap_or_default();
    let arg = &case["arg"];
    let blocks = arg.as_array().map(Vec::as_slice).unwrap_or_default();
    let update = match case["op"].as_str().context("op")? {
        "append" => YrsEngine.append_blocks(&state, blocks)?,
        "insert" => YrsEngine.insert_blocks_after(&state, Some(id), blocks)?,
        "update" => YrsEngine.update_block(&state, id, arg)?,
        "replace" => YrsEngine.replace_block(&state, id, arg)?,
        "delete" => YrsEngine.delete_block(&state, id)?,
        "restore" => YrsEngine.replace_blocks(&state, blocks)?,
        other => bail!("unknown operation {other}"),
    };
    let after = YrsEngine.merge(&[&state, &update])?;
    Ok(json!({
        "state": hex(&after),
        "blocks": YrsEngine.read_blocks(&[&after])?,
        "empty": YrsEngine.is_empty(&update),
    }))
}

fn main() -> Result<()> {
    let mut out = stdout().lock();
    for line in stdin().lock().lines() {
        writeln!(out, "{}", run(&serde_json::from_str(&line?)?)?)?;
    }
    Ok(())
}
