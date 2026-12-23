//! Replays reference vectors generated from the Python agent
//! (`scripts/parity/agent_vectors.py`).

#![allow(clippy::unwrap_used)]

use cyberarche_application::memory::SequentialIds;
use cyberarche_application::use_cases::agent::{
    answer_blocks, expand_block, normalize_block, render_block,
};
use cyberarche_application::use_cases::excalidraw_scene::{Branch, build_mindmap, describe_scene};
use cyberarche_domain::pyvalue::{py_eq, py_str};
use serde_json::{Value, json};

fn branch(value: &Value) -> Branch {
    let children = value["children"].as_array();
    Branch {
        label: py_str(value.get("label").unwrap_or(value)),
        children: children.into_iter().flatten().map(py_str).collect(),
    }
}

fn result(kind: &str, input: &Value) -> Value {
    let ids = SequentialIds::default();
    match kind {
        "answer" => answer_blocks(&ids, input.as_str().unwrap()).into(),
        "expand" => expand_block(&ids, input.clone()).into(),
        "normalize" => normalize_block(input.clone()),
        "render" => render_block(input).into(),
        "describe" => describe_scene(input).into(),
        "mindmap" => {
            let branches: Vec<Branch> = input[1].as_array().unwrap().iter().map(branch).collect();
            build_mindmap(input[0].as_str().unwrap(), &branches)
        }
        other => json!(format!("unknown vector {other}")),
    }
}

/// Numbers block ids by position: Python draws them in another order, which
/// callers cannot observe. Equal ids stay equal.
fn number_ids(blocks: &mut Value) {
    let mut seen: Vec<Value> = Vec::new();
    for block in blocks.as_array_mut().into_iter().flatten() {
        let Some(id) = block.get_mut("id") else {
            continue;
        };
        let known = seen.iter().position(|other| other == id);
        let position = known.unwrap_or_else(|| {
            seen.push(id.clone());
            seen.len() - 1
        });
        *id = json!(position);
    }
}

#[test]
fn agent_helpers_match_python() {
    let vectors = include_str!("vectors/agent.jsonl");
    let mut failures = Vec::new();
    for line in vectors.lines() {
        let mut vector: Value = serde_json::from_str(line).unwrap();
        let kind = vector[0].as_str().unwrap();
        let mut actual = result(kind, &vector[1]);
        if matches!(kind, "answer" | "expand") {
            number_ids(&mut actual);
            number_ids(&mut vector[2]);
        }
        if !py_eq(&actual, &vector[2]) {
            failures.push(format!("{line}\n  got {actual}"));
        }
    }
    let shown = failures.iter().take(8).cloned().collect::<Vec<_>>();
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        shown.join("\n")
    );
}
