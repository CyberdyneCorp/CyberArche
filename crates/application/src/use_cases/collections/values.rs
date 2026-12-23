//! Validation of values written to a row.

use crate::error::{AppError, AppResult};
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType};
use cyberarche_domain::formula::FormulaValue;
use cyberarche_domain::ids::DocumentId;
use cyberarche_domain::pyvalue::{Num, json_number, parse_float, py_str};
use serde_json::Value;

/// The property, unless it is unknown or computed.
pub(super) fn settable<'a>(
    collection: &'a Collection,
    property_id: &str,
) -> AppResult<&'a PropertyDef> {
    let property = collection
        .property(property_id)
        .ok_or_else(|| AppError::validation(&format!("unknown property {property_id}")))?;
    match property.kind {
        PropertyType::Formula => Err(AppError::validation("formula properties are read-only")),
        PropertyType::Rollup => Err(AppError::validation("rollup properties are read-only")),
        _ => Ok(property),
    }
}

/// The stored form of a value. Empty clears to null, except that a checkbox is
/// always a boolean and a multi-select always a list.
pub(super) fn coerce(property: &PropertyDef, value: &Value) -> AppResult<Value> {
    match property.kind {
        PropertyType::Checkbox => Ok(FormulaValue::from(value).truthy().into()),
        PropertyType::MultiSelect => options(property, value),
        _ if is_blank(value) => Ok(Value::Null),
        PropertyType::Number => number(value),
        PropertyType::Select => option(property, value),
        _ => Ok(py_str(value).into()),
    }
}

fn is_blank(value: &Value) -> bool {
    value.is_null() || value.as_str() == Some("")
}

fn number(value: &Value) -> AppResult<Value> {
    let parsed = match value {
        Value::Bool(flag) => Some(f64::from(u8::from(*flag))),
        Value::Number(number) => Some(json_number(number).as_f64()),
        Value::String(text) => parse_float(text),
        _ => None,
    };
    // JSON cannot store infinities or NaN.
    parsed
        .filter(|number| number.is_finite())
        .map(|number| Num::normalized(number).to_json())
        .ok_or_else(|| AppError::validation("value must be a number"))
}

fn option(property: &PropertyDef, value: &Value) -> AppResult<Value> {
    let text = py_str(value);
    if property.options.contains(&text) {
        Ok(text.into())
    } else {
        Err(AppError::validation(&format!(
            "'{text}' is not an allowed option"
        )))
    }
}

fn options(property: &PropertyDef, value: &Value) -> AppResult<Value> {
    match value {
        Value::Array(items) => items.iter().map(|item| option(property, item)).collect(),
        blank if is_blank(blank) => Ok(Value::Array(Vec::new())),
        _ => Err(AppError::validation("multi_select value must be a list")),
    }
}

/// The distinct ids of a relation write: a list or a single id.
pub(super) fn relation_ids(value: &Value) -> Vec<DocumentId> {
    let items = match value {
        Value::Array(items) => items.as_slice(),
        single => std::slice::from_ref(single),
    };
    let mut ids: Vec<DocumentId> = Vec::new();
    for item in items.iter().filter(|item| !is_blank(item)) {
        let id = DocumentId::from(py_str(item));
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}
