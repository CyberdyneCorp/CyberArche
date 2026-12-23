//! Tolerant reading of answers: a missing or mistyped field counts as absent.

use cyberarche_domain::pyvalue::py_str;
use serde_json::Value;

/// The field as text; numbers are converted.
pub(crate) fn optional_text(object: &Value, field: &str) -> Option<String> {
    let value = object.get(field).filter(|value| !value.is_null());
    value.map(py_str)
}

pub(crate) fn filled_text(object: &Value, field: &str) -> Option<String> {
    optional_text(object, field).filter(|text| !text.is_empty())
}

pub(crate) fn text(object: &Value, field: &str) -> String {
    optional_text(object, field).unwrap_or_default()
}

pub(crate) fn list<'a>(object: &'a Value, field: &str) -> &'a [Value] {
    let list = object.get(field).and_then(Value::as_array);
    list.map(Vec::as_slice).unwrap_or_default()
}

/// The objects in a list; anything else in it is skipped.
pub(crate) fn objects<'a>(object: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    let items = list(object, field).iter();
    items.filter(|item| item.is_object())
}
