//! Rollup aggregation for collections (collections-relations-rollups spec).
//!
//! `values` holds one entry per linked row, null when the row has no value, so
//! `count` counts links. Other functions skip entries they cannot interpret.

use crate::pydatetime::PyDateTime;
use crate::pyvalue::{Num, py_str, to_number};
use serde_json::Value;
use std::cmp::Ordering;

pub const ROLLUP_FUNCTIONS: [&str; 8] = [
    "count", "sum", "average", "min", "max", "earliest", "latest", "list",
];

/// Aggregates `values`; an unknown function yields null.
pub fn aggregate(function: &str, values: &[Value]) -> Value {
    match function {
        "count" => Value::from(values.len()),
        "sum" => sum(&numbers(values)).to_json(),
        "average" => average(&numbers(values)),
        "min" => pick(&numbers(values), Ordering::Less),
        "max" => pick(&numbers(values), Ordering::Greater),
        "earliest" => pick_date(values, Ordering::Less),
        "latest" => pick_date(values, Ordering::Greater),
        "list" => Value::String(distinct(values).join(", ")),
        _ => Value::Null,
    }
}

fn numbers(values: &[Value]) -> Vec<Num> {
    values.iter().filter_map(to_number).collect()
}

/// `sum()`: exact for ints. From the first float on, later floats are added with
/// compensation (Python 3.12+); that first float is not.
fn sum(numbers: &[Num]) -> Num {
    let first_float = numbers
        .iter()
        .position(|number| matches!(number, Num::Float(_)));
    let (ints, rest) = numbers.split_at(first_float.unwrap_or(numbers.len()));
    let whole = ints.iter().fold(0_i128, |total, number| match number {
        Num::Int(value) => total.saturating_add(*value),
        Num::Float(_) => total,
    });
    let Some((first, rest)) = rest.split_first() else {
        return Num::Int(whole);
    };
    let (mut total, mut compensation) = (whole as f64 + first.as_f64(), 0.0_f64);
    for number in rest {
        let value = number.as_f64();
        let next = total + value;
        if matches!(number, Num::Float(_)) {
            compensation += if total.abs() >= value.abs() {
                (total - next) + value
            } else {
                (value - next) + total
            };
        }
        total = next;
    }
    let usable = compensation != 0.0 && compensation.is_finite();
    Num::Float(if usable { total + compensation } else { total })
}

fn average(numbers: &[Num]) -> Value {
    if numbers.is_empty() {
        return Value::Null;
    }
    Num::Float(sum(numbers).as_f64() / numbers.len() as f64).to_json()
}

/// The first number that no later one beats in the `wanted` direction.
fn pick(numbers: &[Num], wanted: Ordering) -> Value {
    let better = |best: Num, next: Num| {
        if next.as_f64().partial_cmp(&best.as_f64()) == Some(wanted) {
            next
        } else {
            best
        }
    };
    numbers
        .iter()
        .copied()
        .reduce(better)
        .map_or(Value::Null, Num::to_json)
}

/// The original value holding the earliest or latest date.
///
/// Dates with and without an offset cannot be ordered against each other; such
/// a mix yields null.
fn pick_date(values: &[Value], wanted: Ordering) -> Value {
    let mut best: Option<(PyDateTime, &Value)> = None;
    for value in values {
        let Some(date) = value
            .as_str()
            .and_then(|text| PyDateTime::parse(text.trim()))
        else {
            continue;
        };
        let Some((current, _)) = best else {
            best = Some((date, value));
            continue;
        };
        match date.compare(&current) {
            None => return Value::Null,
            Some(order) if order == wanted => best = Some((date, value)),
            Some(_) => {}
        }
    }
    best.map_or(Value::Null, |(_, value)| value.clone())
}

fn distinct(values: &[Value]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for value in values {
        if value.is_null() || value.as_str() == Some("") {
            continue;
        }
        let text = py_str(value);
        if !seen.contains(&text) {
            seen.push(text);
        }
    }
    seen
}
