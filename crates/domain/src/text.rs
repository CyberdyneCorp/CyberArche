use crate::error::{DomainError, DomainResult};

/// A trimmed, non-empty name of at most `max` characters.
pub(crate) fn valid_name(what: &str, name: &str, max: usize) -> DomainResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DomainError::validation(format!(
            "{what} name must not be empty"
        )));
    }
    if name.chars().count() > max {
        return Err(DomainError::validation(format!(
            "{what} name exceeds {max} characters"
        )));
    }
    Ok(name.to_owned())
}
