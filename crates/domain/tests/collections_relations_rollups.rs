//! Rollup aggregation.

use cyberarche_domain::rollup::{ROLLUP_FUNCTIONS, aggregate};
use serde_json::{Value, json};

#[track_caller]
fn check(function: &str, values: Value, expected: Value) {
    let values = values.as_array().map(Vec::as_slice).unwrap_or_default();
    let result = aggregate(function, values);
    let equal = match (result.as_f64(), expected.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => result == expected,
    };
    assert!(
        equal,
        "{function}({values:?}) = {result}, expected {expected}"
    );
}

#[test]
fn aggregate_count_counts_links_regardless_of_value() {
    check("count", json!([null, 5, "x"]), json!(3));
    check("count", json!([]), json!(0));
}

#[test]
fn aggregate_numeric_functions_ignore_non_numeric() {
    let values = json!([10, "5", null, "x", 3]);
    check("sum", values.clone(), json!(18));
    check("min", values.clone(), json!(3));
    check("max", values, json!(10));
    check("average", json!([2, 4, "x"]), json!(3));
    check("sum", json!(["x", null]), json!(0));
    for function in ["average", "min", "max"] {
        check(function, json!([]), Value::Null);
    }
}

#[test]
fn aggregate_dates_earliest_and_latest() {
    let values = json!(["2026-03-01", "2026-01-15", "garbage", null, "2026-02-20"]);
    check("earliest", values.clone(), json!("2026-01-15"));
    check("latest", values, json!("2026-03-01"));
    let times = json!(["2026-01-01T09:00:00", "2026-01-01T18:00:00"]);
    check("latest", times, json!("2026-01-01T18:00:00"));
    check("earliest", json!(["nope"]), Value::Null);
}

#[test]
fn aggregate_list_joins_distinct_non_empty() {
    check(
        "list",
        json!(["a", "b", "a", null, "", "c"]),
        json!("a, b, c"),
    );
    check("list", json!([1, 2, 1]), json!("1, 2"));
    check("list", json!([null, ""]), json!(""));
}

#[test]
fn aggregate_unknown_function_is_none() {
    check("median", json!([1, 2, 3]), Value::Null);
    check("", json!([]), Value::Null);
    for function in ["count", "sum", "list"] {
        assert!(ROLLUP_FUNCTIONS.contains(&function));
    }
}
