//! Reads variables from the environment and from a `.env` file.

use anyhow::{Context, Result, bail};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{([^}:]*)(?::-([^}]*))?\}").expect("valid pattern"));

/// Variables by name, whatever the case of the name.
#[derive(Debug, Clone, Default)]
pub struct Environment(HashMap<String, String>);

impl Environment {
    /// The variables of this process, and those of a `.env` file in the working
    /// directory that the process does not have.
    pub fn load() -> Result<Self> {
        let process = std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        });
        Ok(Self::with_file(process, &read_file(Path::new(".env"))?))
    }

    pub fn with_file(process: impl IntoIterator<Item = (String, String)>, file: &str) -> Self {
        let mut variables = Self::default();
        for (name, value) in process {
            variables.0.insert(name.to_uppercase(), value);
        }
        let mut from_file = Self::default();
        for (name, value) in file.lines().filter_map(assignment) {
            let value = REFERENCE.replace_all(&value, |reference: &Captures| {
                let name = &reference[1];
                let known = variables.get(name).or_else(|| from_file.get(name));
                let default = reference.get(2).map_or("", |default| default.as_str());
                known.unwrap_or(default).to_owned()
            });
            let value = value.into_owned();
            from_file.0.insert(name.to_uppercase(), value);
        }
        for (name, value) in from_file.0 {
            variables.0.entry(name).or_insert(value);
        }
        variables
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(&name.to_uppercase()).map(String::as_str)
    }

    pub fn text(&self, name: &str, default: &str) -> String {
        self.get(name).unwrap_or(default).to_owned()
    }

    /// `None` when the variable is missing or empty.
    pub fn optional(&self, name: &str) -> Option<String> {
        self.get(name)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    }

    pub fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T> {
        let Some(value) = self.get(name) else {
            return Ok(default);
        };
        let number = value.trim().parse().ok();
        number.with_context(|| format!("{name} must be a whole number, not {value:?}"))
    }

    pub fn flag(&self, name: &str, default: bool) -> Result<bool> {
        let Some(value) = self.get(name) else {
            return Ok(default);
        };
        match value.trim().to_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => Ok(true),
            "0" | "false" | "f" | "no" | "n" | "off" => Ok(false),
            _ => bail!("{name} must be true or false, not {value:?}"),
        }
    }

    pub fn list(&self, name: &str, default: &[&str]) -> Result<Vec<String>> {
        let Some(value) = self.get(name) else {
            return Ok(default.iter().map(|&item| item.to_owned()).collect());
        };
        serde_json::from_str(value)
            .with_context(|| format!("{name} must be a JSON list of texts, not {value:?}"))
    }
}

fn read_file(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        read => read.with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Reads `NAME=value`, where the value may be quoted and a comment may follow.
fn assignment(line: &str) -> Option<(&str, String)> {
    let line = line.trim_start();
    let line = line.strip_prefix("export ").unwrap_or(line);
    let (name, value) = line.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.starts_with('#') {
        return None;
    }
    let value = value.trim();
    let quoted = |quote: char| {
        let rest = value.strip_prefix(quote)?;
        Some(&rest[..rest.rfind(quote)?])
    };
    let value = if let Some(text) = quoted('"') {
        text.replace("\\n", "\n").replace("\\\"", "\"")
    } else if let Some(text) = quoted('\'') {
        text.to_owned()
    } else {
        let comment = value.find(" #").unwrap_or(value.len());
        value[..comment].trim_end().to_owned()
    };
    Some((name, value))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn read(file: &str) -> Environment {
        let process = [("PORT".to_owned(), "1".to_owned())];
        Environment::with_file(process, file)
    }

    #[test]
    fn the_process_wins_over_the_file() {
        let variables = read("PORT=2\nHOST=here");
        assert_eq!(variables.get("PORT"), Some("1"));
        assert_eq!(variables.get("host"), Some("here"));
    }

    #[test]
    fn values_may_be_quoted_commented_and_refer_to_others() {
        let file = r#"
            # A=commented
            export A="with # hash"   # a comment
            B='single'
            C=plain # a comment
            D=["http://a.test"]
            E=${PORT}-${B}-${NOPE:-default}-${NOPE}
            F=<two words>
            not an assignment
        "#;
        let variables = read(file);
        let expected = [
            ("A", "with # hash"),
            ("B", "single"),
            ("C", "plain"),
            ("D", r#"["http://a.test"]"#),
            ("E", "1-single-default-"),
            ("F", "<two words>"),
        ];
        for (name, value) in expected {
            assert_eq!(variables.get(name), Some(value), "{name}");
        }
    }

    #[test]
    fn unreadable_values_are_errors_that_name_the_variable() {
        let variables = read("N=x\nB=maybe\nL=a,b");
        assert!(format!("{:#}", variables.number("N", 1).unwrap_err()).contains("N must be"));
        assert!(format!("{:#}", variables.flag("B", true).unwrap_err()).contains("B must be"));
        assert!(format!("{:#}", variables.list("L", &[]).unwrap_err()).contains("L must be"));
    }
}
