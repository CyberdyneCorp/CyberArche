//! Filtering and sorting rows through a view.
#![allow(clippy::unwrap_used)]

use cyberarche_domain::collections::{Filter, Sort, View, ViewKind, apply_view};
use cyberarche_domain::documents::{Document, NewDocument};
use serde_json::{Value, json};

fn row(id: &str, title: &str, properties: Value) -> Document {
    let new = NewDocument {
        id: id.into(),
        workspace_id: "ws-1".into(),
        tenant_id: "acme".into(),
        title: title.to_owned(),
        parent_id: None,
        position: 0,
        created_by: "alice".into(),
        created_at: "2026-01-01T00:00:00Z".parse().unwrap(),
        teamspace_id: None,
        collection_id: Some("col-1".into()),
    };
    let mut row = Document::create(new).unwrap();
    row.properties = properties.as_object().unwrap().clone();
    row
}

fn applied(rows: &[Document], filters: &[(&str, &str, Value)], sorts: &[(&str, &str)]) -> String {
    let mut view = View::new("v", "V", ViewKind::Table);
    let filter = |(property, op, value): &(&str, &str, Value)| Filter {
        property_id: (*property).to_owned(),
        op: (*op).to_owned(),
        value: value.clone(),
    };
    let sort = |(property, direction): &(&str, &str)| Sort {
        property_id: (*property).to_owned(),
        direction: (*direction).to_owned(),
    };
    view.filters = filters.iter().map(filter).collect();
    view.sorts = sorts.iter().map(sort).collect();
    let rows = apply_view(rows.to_vec(), &view);
    rows.iter()
        .map(|row| row.id.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn apply_view_filters_eq_and_contains() {
    let rows = [
        row("d1", "A", json!({"status": "todo", "tags": ["x", "y"]})),
        row("d2", "B", json!({"status": "done", "tags": ["y"]})),
        row("d3", "C", json!({"status": "todo", "tags": ["z"]})),
    ];
    assert_eq!(
        applied(&rows, &[("status", "eq", json!("todo"))], &[]),
        "d1 d3"
    );
    assert_eq!(
        applied(&rows, &[("tags", "contains", json!("x"))], &[]),
        "d1"
    );
}

#[test]
fn apply_view_empty_and_not_empty() {
    let rows = [
        row("d1", "A", json!({"note": ""})),
        row("d2", "B", json!({"note": "hi"})),
        row("d3", "C", json!({})),
    ];
    assert_eq!(
        applied(&rows, &[("note", "is_empty", Value::Null)], &[]),
        "d1 d3"
    );
    assert_eq!(
        applied(&rows, &[("note", "not_empty", Value::Null)], &[]),
        "d2"
    );
}

#[test]
fn apply_view_numeric_vs_string_comparison() {
    let rows = [
        row("d1", "A", json!({"score": 2})),
        row("d2", "B", json!({"score": 10})),
        row("d3", "C", json!({"score": 1})),
    ];
    assert_eq!(applied(&rows, &[("score", "gt", json!(5))], &[]), "d2");
    assert_eq!(applied(&rows, &[], &[("score", "asc")]), "d3 d1 d2");
}

#[test]
fn apply_view_multi_key_and_title_sort() {
    let rows = [
        row("d1", "Banana", json!({"group": "b"})),
        row("d2", "apple", json!({"group": "a"})),
        row("d3", "Cherry", json!({"group": "a"})),
    ];
    assert_eq!(
        applied(&rows, &[], &[("group", "asc"), ("__title__", "asc")]),
        "d2 d3 d1"
    );
    assert_eq!(applied(&rows, &[], &[("__title__", "desc")]), "d3 d1 d2");
}
