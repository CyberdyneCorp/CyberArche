//! Agent skills (ai-agent spec): a reusable instruction with `{variable}` slots.

use crate::ids::{AgentSkillId, TenantId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::sync::LazyLock;

static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([a-zA-Z_][a-zA-Z0-9_]*)\}").expect("valid pattern"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkill {
    pub id: AgentSkillId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub instruction: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub description: String,
    pub variables: Vec<String>,
}

/// Variable names in order of first use, without repeats.
pub fn parse_variables(instruction: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for found in VARIABLE.captures_iter(instruction) {
        if !names.iter().any(|name| *name == found[1]) {
            names.push(found[1].to_owned());
        }
    }
    names
}

/// Fills in declared variables, empty when no value is given. Undeclared
/// placeholders stay as they are, so literal braces survive.
pub fn expand(instruction: &str, variables: &[String], values: &HashMap<String, String>) -> String {
    let fill = |found: &Captures<'_>| {
        if variables.iter().any(|name| *name == found[1]) {
            values.get(&found[1]).cloned().unwrap_or_default()
        } else {
            found[0].to_owned()
        }
    };
    VARIABLE.replace_all(instruction, fill).into_owned()
}
