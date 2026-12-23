//! Python value semantics for stored property values.
//!
//! Collections, rollups and formulas have always compared, parsed and printed
//! values with Python's rules, and saved views depend on the results.

use serde_json::{Number, Value};

/// A number that keeps Python's distinction between `int` and `float`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Int(i128),
    Float(f64),
}

impl Num {
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Int(value) => value as f64,
            Self::Float(value) => value,
        }
    }

    /// A float with no fractional part becomes an int, when it fits.
    pub fn normalized(value: f64) -> Self {
        // 2^126 fits an i128; beyond that a float is kept.
        if value.is_finite() && value.fract() == 0.0 && value.abs() < 8.5e37 {
            Self::Int(value as i128)
        } else {
            Self::Float(value)
        }
    }

    /// JSON has no infinities or NaN, so those become null.
    pub fn to_json(self) -> Value {
        match self {
            Self::Int(value) => i64::try_from(value)
                .map(Number::from)
                .or_else(|_| u64::try_from(value).map(Number::from))
                .map_or_else(|_| float_json(value as f64), Value::Number),
            Self::Float(value) => float_json(value),
        }
    }
}

fn float_json(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

pub fn json_number(number: &Number) -> Num {
    if let Some(value) = number.as_i64() {
        Num::Int(value.into())
    } else if let Some(value) = number.as_u64() {
        Num::Int(value.into())
    } else {
        Num::Float(number.as_f64().unwrap_or(f64::NAN))
    }
}

/// `float(text)`; `None` where Python raises `ValueError`.
pub fn parse_float(text: &str) -> Option<f64> {
    let text = text.trim();
    if !text.contains('_') {
        return text.parse().ok();
    }
    let bytes = text.as_bytes();
    let between_digits = |at: usize| {
        at > 0
            && bytes[at - 1].is_ascii_digit()
            && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)
    };
    let valid = (0..bytes.len()).all(|at| bytes[at] != b'_' || between_digits(at));
    valid.then(|| text.replace('_', "").parse().ok())?
}

/// A number from a JSON number or numeric string. Booleans are not numbers.
pub fn to_number(value: &Value) -> Option<Num> {
    match value {
        Value::Number(number) => Some(json_number(number)),
        Value::String(text) => parse_float(text).map(Num::normalized),
        _ => None,
    }
}

/// `repr(float)`.
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_owned();
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..16).contains(&exponent) {
        let plain = format!("{value}");
        return if plain.contains('.') {
            plain
        } else {
            plain + ".0"
        };
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.abs())
}

/// `str(value)`.
pub fn py_str(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => py_repr(other),
    }
}

/// `repr(value)`.
pub fn py_repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Number(number) => match json_number(number) {
            Num::Int(value) => value.to_string(),
            Num::Float(value) => float_repr(value),
        },
        Value::String(text) => str_repr(text),
        Value::Array(items) => {
            format!(
                "[{}]",
                items.iter().map(py_repr).collect::<Vec<_>>().join(", ")
            )
        }
        Value::Object(map) => {
            let entries = map
                .iter()
                .map(|(k, v)| format!("{}: {}", str_repr(k), py_repr(v)));
            format!("{{{}}}", entries.collect::<Vec<_>>().join(", "))
        }
    }
}

/// `repr(str)`.
pub fn str_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => out.extend(['\\', c]),
            c if c.is_control() || c == '\u{ad}' => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `left == right`, where `1 == 1.0 == True`.
pub fn py_eq(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| py_eq(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => match (numeric(left), numeric(right)) {
            (Some(Num::Int(a)), Some(Num::Int(b))) => a == b,
            (Some(a), Some(b)) => a.as_f64() == b.as_f64(),
            (None, None) => left == right,
            _ => false,
        },
    }
}

fn numeric(value: &Value) -> Option<Num> {
    match value {
        Value::Bool(flag) => Some(Num::Int((*flag).into())),
        Value::Number(number) => Some(json_number(number)),
        _ => None,
    }
}
