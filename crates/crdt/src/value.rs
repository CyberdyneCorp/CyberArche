//! JSON to and from the values that Yjs stores.

use serde_json::{Number, Value};
use std::collections::BTreeMap;
use yrs::Any;

/// Whole numbers become integers, as in the web editor. Those past 2^53 become a
/// BigInt there, and those past 64 bits a float.
pub(crate) fn to_any(value: &Value) -> Any {
    match value {
        Value::Null => Any::Null,
        Value::Bool(value) => Any::Bool(*value),
        Value::Number(number) => number_to_any(number),
        Value::String(text) => Any::from(text.as_str()),
        Value::Array(items) => Any::Array(items.iter().map(to_any).collect()),
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(key, value)| (key.clone(), to_any(value)));
            Any::Map(std::sync::Arc::new(fields.collect()))
        }
    }
}

fn number_to_any(number: &Number) -> Any {
    let number = match number.as_i64() {
        Some(number) => yrs::any::Number::Int(number),
        None => yrs::any::Number::try_i64(number.as_f64().unwrap_or(f64::NAN)),
    };
    Any::Number(number)
}

/// Object keys come out sorted, because Yjs keeps no order for them. Values that
/// JSON cannot express become null.
pub(crate) fn from_any(value: &Any) -> Value {
    match value {
        Any::Null | Any::Undefined | Any::Buffer(_) => Value::Null,
        Any::Bool(value) => Value::Bool(*value),
        Any::Number(yrs::any::Number::Int(number)) => Value::from(*number),
        Any::Number(yrs::any::Number::Float(number)) => Value::from(*number),
        Any::String(text) => Value::from(text.as_ref()),
        Any::Array(items) => items.iter().map(from_any).collect(),
        Any::Map(fields) => {
            let sorted: BTreeMap<&String, &Any> = fields.iter().collect();
            sorted
                .into_iter()
                .map(|(key, value)| (key.clone(), from_any(value)))
                .collect()
        }
    }
}
