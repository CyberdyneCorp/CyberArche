//! Replays reference vectors generated from the Python domain
//! (`scripts/parity/domain_vectors.py`).
#![allow(clippy::unwrap_used)]

use chrono::{DateTime, TimeZone, Utc};
use cyberarche_domain::agent_persona::looks_like_secret;
use cyberarche_domain::collections::{Filter, Sort, View, ViewKind, apply_view};
use cyberarche_domain::connectors::slugify;
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::formula::{FormulaValue, evaluate_formula, validate_formula};
use cyberarche_domain::markdown_blocks::markdown_to_blocks;
use cyberarche_domain::rollup::aggregate;
use cyberarche_domain::scheduled_agents::{next_cron_time, validate_cron};
use cyberarche_domain::snapshots::diff_blocks;
use serde_json::{Value, json};

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 1, 9, 30, 0).unwrap()
}

fn vectors(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn tagged(value: &FormulaValue) -> Value {
    let kind = match value {
        FormulaValue::None => "NoneType",
        FormulaValue::Bool(_) => "bool",
        FormulaValue::Int(_) => "int",
        FormulaValue::Float(_) => "float",
        FormulaValue::Str(_) => "str",
        FormulaValue::List(_) => "list",
        FormulaValue::Dict(_) => "dict",
        FormulaValue::DateTime(_) => "datetime",
        FormulaValue::Delta(_) => "timedelta",
    };
    json!([kind, value.py_str()])
}

fn report(failures: &[String], total: usize) {
    let shown = failures
        .iter()
        .take(40)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        failures.is_empty(),
        "{} of {total} vectors differ:\n{shown}",
        failures.len()
    );
}

fn props(name: &str) -> FormulaValue {
    let props = json!({
        "Int": 7, "Neg": -3, "Zero": 0, "Float": 2.5, "Big": 1e16, "Small": 0.00001,
        "Text": "Widget", "Num": "42", "Dec": "3.50", "Empty": "", "Quote": "it's",
        "Yes": true, "No": false, "Tags": ["a", "b"], "NoTags": [], "Date": "2026-01-11",
        "Stamp": "2026-01-11T10:00:00+02:00", "Uni": "Ünï ß",
    });
    props
        .get(name)
        .map_or(FormulaValue::None, FormulaValue::from)
}

#[test]
fn formulas_match_python() {
    let vectors = vectors(include_str!("vectors/formulas.jsonl"));
    let mut failures = Vec::new();
    for vector in &vectors {
        let source = vector["expr"].as_str().unwrap();
        let valid = validate_formula(source).is_ok();
        let result = match evaluate_formula(source, &props, now()) {
            Ok(value) => tagged(&value),
            Err(_) => json!("unsupported"),
        };
        // A rejected formula is never stored, so only its rejection matters.
        let same_result = !valid || vector["result"] == result;
        if vector["valid"] != json!(valid) || !same_result {
            failures.push(format!("{vector} got valid={valid} result={result}"));
        }
    }
    report(&failures, vectors.len());
}

#[test]
fn rollups_match_python() {
    let vectors = vectors(include_str!("vectors/rollups.jsonl"));
    let mut failures = Vec::new();
    for vector in &vectors {
        let values = vector["values"].as_array().unwrap();
        let result = aggregate(vector["function"].as_str().unwrap(), values);
        let expected = &vector["result"];
        // JSON cannot carry NaN or infinity, and an unorderable date mix is blank.
        let blank = ["nan", "inf", "-inf"]
            .iter()
            .any(|text| *expected == json!(["float", text]));
        let expected = if blank || *expected == "error" {
            json!(["NoneType", "None"])
        } else if expected[0] == "int"
            && text(&expected[1]).parse::<i128>().unwrap() > u64::MAX.into()
        {
            // Past 64 bits the JSON number is a float, which is how clients read it.
            tagged(&FormulaValue::Float(text(&expected[1]).parse().unwrap()))
        } else {
            expected.clone()
        };
        if expected != tagged(&FormulaValue::from(&result)) {
            failures.push(format!("{vector} got {result}"));
        }
    }
    report(&failures, vectors.len());
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

fn row(source: &Value) -> Document {
    let document = Document::create(NewDocument {
        id: text(&source[0]).into(),
        workspace_id: "w".into(),
        tenant_id: "t".into(),
        title: text(&source[1]),
        parent_id: None,
        position: 0,
        created_by: "u".into(),
        created_at: now(),
        teamspace_id: None,
        collection_id: None,
    });
    let properties = json!({ "p": source[2] }).as_object().unwrap().clone();
    document.unwrap().with_properties(properties, now())
}

#[test]
fn views_match_python() {
    let mut vectors = vectors(include_str!("vectors/views.jsonl"));
    let rows: Vec<Document> = vectors.remove(0)["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(row)
        .collect();
    let mut failures = Vec::new();
    for vector in &vectors {
        let mut view = View::new("v", "V", ViewKind::Table);
        view.filters = vector["filters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| Filter {
                property_id: text(&f[0]),
                op: text(&f[1]),
                value: f[2].clone(),
            })
            .collect();
        view.sorts = vector["sorts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| Sort {
                property_id: text(&s[0]),
                direction: text(&s[1]),
            })
            .collect();
        let ids: Vec<String> = apply_view(rows.clone(), &view)
            .into_iter()
            .map(|row| row.id.0)
            .collect();
        if vector["ids"] != json!(ids) {
            failures.push(format!("{vector} got {ids:?}"));
        }
    }
    report(&failures, vectors.len());
}

#[test]
fn markdown_matches_python() {
    let vectors = vectors(include_str!("vectors/markdown.jsonl"));
    let mut failures = Vec::new();
    for vector in &vectors {
        let mut next = 0;
        let blocks = markdown_to_blocks(vector["text"].as_str().unwrap(), &mut || {
            next += 1;
            format!("b{}", next - 1)
        });
        if vector["blocks"] != json!(blocks) {
            failures.push(format!("{vector} got {}", json!(blocks)));
        }
    }
    report(&failures, vectors.len());
}

fn misc_result(vector: &Value) -> (Value, Value) {
    if let Some(cron) = vector["cron"].as_str() {
        let after = text(&vector["after"]).parse::<DateTime<Utc>>().unwrap();
        let next = validate_cron(cron).and_then(|()| next_cron_time(cron, after));
        let expected = vector["next"]
            .as_str()
            .map(|time| time.parse::<DateTime<Utc>>().unwrap());
        return (json!(expected), json!(next.ok()));
    }
    if let Some(name) = vector["name"].as_str() {
        return (vector["slug"].clone(), json!(slugify(name).ok()));
    }
    if let Some(note) = vector["secret_text"].as_str() {
        return (vector["secret"].clone(), json!(looks_like_secret(note)));
    }
    let blocks = |key: &str| vector[key].as_array().unwrap().clone();
    let diff = diff_blocks(&blocks("old"), &blocks("new"));
    (
        vector["diff"].clone(),
        json!([diff.added, diff.removed, diff.modified]),
    )
}

#[test]
fn cron_slugs_secrets_and_diffs_match_python() {
    let vectors = vectors(include_str!("vectors/misc.jsonl"));
    let mut failures = Vec::new();
    for vector in &vectors {
        let (expected, got) = misc_result(vector);
        if expected != got {
            failures.push(format!("{vector} got {got}"));
        }
    }
    report(&failures, vectors.len());
}
