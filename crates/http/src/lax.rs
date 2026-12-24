//! Field types that accept the same spellings as the first version of the API:
//! numbers and booleans in strings, and times in several formats.

use chrono::{DateTime, Utc};
use cyberarche_domain::pydatetime::PyDateTime;
use serde::de::Error;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Above this many seconds a timestamp must be in milliseconds.
const MAX_SECONDS: f64 = 2e10;

pub fn int<'de, D: Deserializer<'de>, T: TryFrom<i64>>(input: D) -> Result<T, D::Error> {
    read(input, "a valid integer", |value| {
        T::try_from(as_integer(value)?).ok()
    })
}

pub fn optional_int<'de, D: Deserializer<'de>, T: TryFrom<i64>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    read(input, "a valid integer", |value| match value {
        Value::Null => Some(None),
        value => T::try_from(as_integer(value)?).ok().map(Some),
    })
}

pub fn flag<'de, D: Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    read(input, "a valid boolean", as_flag)
}

/// Times without an offset are in UTC.
pub fn optional_time<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    read(input, "a valid datetime", |value| match value {
        Value::Null => Some(None),
        value => as_time(value).map(Some),
    })
}

/// Text of 1 to `MAX` characters.
pub fn text<'de, D: Deserializer<'de>, const MAX: usize>(input: D) -> Result<String, D::Error> {
    let text = String::deserialize(input)?;
    if text.is_empty() || text.chars().count() > MAX {
        return Err(D::Error::custom(format!("expected 1 to {MAX} characters")));
    }
    Ok(text)
}

/// Tells null from a field that is left out, together with `default`.
pub fn given<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(input).map(Some)
}

fn read<'de, D: Deserializer<'de>, T>(
    input: D,
    expected: &str,
    convert: impl Fn(&Value) -> Option<T>,
) -> Result<T, D::Error> {
    let value = Value::deserialize(input)?;
    convert(&value).ok_or_else(|| D::Error::custom(format!("expected {expected}")))
}

fn as_integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| whole(number.as_f64()?)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

#[allow(clippy::cast_possible_truncation, reason = "the range is checked")]
fn whole(number: f64) -> Option<i64> {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    (number.fract() == 0.0 && number.abs() <= EXACT).then_some(number as i64)
}

fn as_flag(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_f64()? {
            0.0 => Some(false),
            1.0 => Some(true),
            _ => None,
        },
        Value::String(text) => match text.to_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => Some(true),
            "0" | "false" | "f" | "no" | "n" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn as_time(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::Number(number) => from_timestamp(number.as_f64()?),
        Value::String(text) => match text.trim().parse() {
            Ok(number) => from_timestamp(number),
            Err(_) => from_text(text.trim()),
        },
        _ => None,
    }
}

fn from_text(text: &str) -> Option<DateTime<Utc>> {
    let time = PyDateTime::parse(text)?;
    let offset = chrono::Duration::seconds(i64::from(time.offset.unwrap_or(0)));
    Some(time.local.checked_sub_signed(offset)?.and_utc())
}

#[allow(clippy::cast_possible_truncation, reason = "chrono checks the range")]
fn from_timestamp(number: f64) -> Option<DateTime<Utc>> {
    let seconds = if number.abs() > MAX_SECONDS {
        number / 1e3
    } else {
        number
    };
    DateTime::from_timestamp_micros((seconds * 1e6).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn integers_may_be_text_or_whole_floats() {
        for value in [json!(7), json!(7.0), json!("7"), json!(" 7 ")] {
            assert_eq!(as_integer(&value), Some(7), "{value}");
        }
        for value in [json!(7.5), json!("x"), json!(1e300), json!(true), json!([])] {
            assert_eq!(as_integer(&value), None, "{value}");
        }
        assert!(int::<_, i32>(json!(3_000_000_000_i64)).is_err());
    }

    #[test]
    fn flags_may_be_words_or_numbers() {
        for value in [
            json!(true),
            json!(1),
            json!("yes"),
            json!("True"),
            json!("ON"),
        ] {
            assert_eq!(as_flag(&value), Some(true), "{value}");
        }
        for value in [json!(false), json!(0), json!("no"), json!("off")] {
            assert_eq!(as_flag(&value), Some(false), "{value}");
        }
        for value in [json!(2), json!("maybe"), json!(null)] {
            assert_eq!(as_flag(&value), None, "{value}");
        }
    }

    #[test]
    fn times_are_read_in_every_format() {
        let expected = "2030-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        for value in [
            json!("2030-01-01"),
            json!("2030-01-01T00:00:00"),
            json!("2030-01-01T00:00:00Z"),
            json!("2030-01-01T02:00:00+02:00"),
            json!("2030-01-01T00:00:00.000Z"),
            json!(1_893_456_000),
            json!(1_893_456_000_000_i64),
            json!("1893456000"),
        ] {
            assert_eq!(as_time(&value), Some(expected), "{value}");
        }
        for value in [json!("soon"), json!(true), json!(1e300), json!("")] {
            assert_eq!(as_time(&value), None, "{value}");
        }
    }
}
