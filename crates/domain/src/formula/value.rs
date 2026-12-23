use crate::pydatetime::{PyDateTime, api_duration, format_timedelta};
use crate::pyvalue::{Num, float_repr, json_number, parse_float, py_repr};
use serde_json::{Map, Value};

/// A value during and after evaluation. Dates stay typed, because views compare
/// their `str()` form while the API returns the ISO form.
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaValue {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Dict(Map<String, Value>),
    DateTime(PyDateTime),
    /// A duration in microseconds.
    Delta(i64),
}

impl From<Num> for FormulaValue {
    fn from(number: Num) -> Self {
        match number {
            Num::Int(value) => Self::Int(value),
            Num::Float(value) => Self::Float(value),
        }
    }
}

impl From<&Value> for FormulaValue {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Self::None,
            Value::Bool(flag) => Self::Bool(*flag),
            Value::Number(number) => json_number(number).into(),
            Value::String(text) => Self::Str(text.clone()),
            Value::Array(items) => Self::List(items.clone()),
            Value::Object(map) => Self::Dict(map.clone()),
        }
    }
}

impl FormulaValue {
    pub fn truthy(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bool(flag) => *flag,
            Self::Int(value) => *value != 0,
            Self::Float(value) => *value != 0.0,
            Self::Str(text) => !text.is_empty(),
            Self::List(items) => !items.is_empty(),
            Self::Dict(map) => !map.is_empty(),
            Self::DateTime(_) => true,
            Self::Delta(micros) => *micros != 0,
        }
    }

    /// The operand of an arithmetic operator; booleans count as 0 and 1.
    pub(super) fn operand(&self) -> Option<Num> {
        match self {
            Self::Bool(flag) => Some(Num::Int((*flag).into())),
            Self::Int(value) => Some(Num::Int(*value)),
            Self::Float(value) => Some(Num::Float(*value)),
            _ => None,
        }
    }

    /// The argument of a numeric function: numbers and numeric text.
    pub(super) fn to_number(&self) -> Option<Num> {
        match self {
            Self::Bool(_) => None,
            Self::Str(text) => parse_float(text).map(Num::normalized),
            other => other.operand(),
        }
    }

    pub(super) fn to_datetime(&self) -> Option<PyDateTime> {
        match self {
            Self::DateTime(value) => Some(*value),
            Self::Str(text) => PyDateTime::parse(text.trim()),
            _ => None,
        }
    }

    /// `str(value)`.
    pub fn py_str(&self) -> String {
        match self {
            Self::None => "None".to_owned(),
            Self::Bool(true) => "True".to_owned(),
            Self::Bool(false) => "False".to_owned(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => float_repr(*value),
            Self::Str(text) => text.clone(),
            Self::List(items) => py_repr(&Value::Array(items.clone())),
            Self::Dict(map) => py_repr(&Value::Object(map.clone())),
            Self::DateTime(value) => value.isoformat(' '),
            Self::Delta(micros) => format_timedelta(*micros),
        }
    }

    /// The value views filter and sort on: dates and durations as `str()` text.
    pub fn to_comparable(&self) -> Value {
        match self {
            Self::DateTime(_) | Self::Delta(_) => Value::String(self.py_str()),
            other => other.to_json(),
        }
    }

    /// The value the API returns.
    pub fn to_json(&self) -> Value {
        match self {
            Self::None => Value::Null,
            Self::Bool(flag) => Value::Bool(*flag),
            Self::Int(value) => Num::Int(*value).to_json(),
            Self::Float(value) => Num::Float(*value).to_json(),
            Self::Str(text) => Value::String(text.clone()),
            Self::List(items) => Value::Array(items.clone()),
            Self::Dict(map) => Value::Object(map.clone()),
            Self::DateTime(value) => Value::String(value.api_text()),
            Self::Delta(micros) => Value::String(api_duration(*micros)),
        }
    }

    /// Text for string functions: a missing value is empty.
    pub(super) fn text(&self) -> String {
        if *self == Self::None {
            String::new()
        } else {
            self.py_str()
        }
    }
}
