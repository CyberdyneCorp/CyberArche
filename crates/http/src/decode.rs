//! Reads typed values from requests and tells clients what is wrong with them.

use crate::error::Problem;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use serde_path_to_error::{Error, Path, Segment};

pub fn from_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Problem> {
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let value =
        serde_path_to_error::deserialize(&mut json).map_err(|error| problem("body", &error))?;
    json.end().map_err(|_| malformed("body"))?;
    Ok(value)
}

/// `source` is the part of the request that `value` comes from.
pub fn from_value<T: DeserializeOwned>(source: &str, value: Value) -> Result<T, Problem> {
    serde_path_to_error::deserialize(value).map_err(|error| problem(source, &error))
}

pub fn missing(location: &[&str]) -> Problem {
    Problem {
        kind: "missing",
        location: location.iter().map(|part| json!(part)).collect(),
        message: "Field required".to_owned(),
    }
}

fn malformed(source: &str) -> Problem {
    Problem {
        kind: "json_invalid",
        location: vec![json!(source)],
        message: "JSON decode error".to_owned(),
    }
}

fn problem(source: &str, error: &Error<serde_json::Error>) -> Problem {
    if !error.inner().is_data() {
        return malformed(source);
    }
    let mut location = vec![json!(source)];
    location.extend(segments(error.path()));
    let text = error.inner().to_string();
    // The position in the text is of no use to someone who sent an object.
    let text = text.split(" at line ").next().unwrap_or_default();
    let field = text.strip_prefix("missing field `");
    if let Some(field) = field.and_then(|rest| rest.strip_suffix('`')) {
        location.push(json!(field));
        return Problem {
            location,
            ..missing(&[])
        };
    }
    Problem {
        kind: "value_error",
        location,
        message: format!("Invalid input: {text}"),
    }
}

fn segments(path: &Path) -> impl Iterator<Item = Value> {
    path.iter().filter_map(|segment| match segment {
        Segment::Seq { index } => Some(json!(index)),
        Segment::Map { key } => Some(json!(key)),
        Segment::Enum { .. } | Segment::Unknown => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    #[allow(dead_code, reason = "only the errors matter")]
    struct Outer {
        items: Vec<Inner>,
    }

    #[derive(Debug, Deserialize)]
    #[allow(dead_code, reason = "only the errors matter")]
    struct Inner {
        name: String,
    }

    #[test]
    fn problems_name_the_field() {
        let problem = from_json::<Outer>(br#"{"items": [{"name": "a"}, {}]}"#).unwrap_err();
        assert_eq!(problem.kind, "missing");
        assert_eq!(json!(problem.location), json!(["body", "items", 1, "name"]));

        let problem = from_json::<Outer>(br#"{"items": [{"name": 3}]}"#).unwrap_err();
        assert_eq!(problem.kind, "value_error");
        assert_eq!(json!(problem.location), json!(["body", "items", 0, "name"]));
        let expected = "Invalid input: invalid type: integer `3`, expected a string";
        assert_eq!(problem.message, expected);
    }

    #[test]
    fn malformed_json_is_told_apart() {
        for text in ["{x", "", "{\"items\": []} x"] {
            let problem = from_json::<Outer>(text.as_bytes()).unwrap_err();
            assert_eq!(problem.kind, "json_invalid", "{text}");
        }
    }
}
