//! The tools offered to the model. Their texts are in `tool_specs.json`.

use crate::ports::llm::ToolSpec;
use cyberarche_domain::connectors::split_qualified;
use cyberarche_domain::google_workspace::{
    GoogleConnection, SCOPE_CALENDAR_EVENTS, SCOPE_CALENDAR_FREEBUSY, SCOPE_DOCS, SCOPE_DRIVE,
    SCOPE_GMAIL_READ, SCOPE_SHEETS, SCOPE_SLIDES,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

static GROUPS: LazyLock<HashMap<String, Vec<ToolSpec>>> = LazyLock::new(|| {
    let groups: HashMap<String, Vec<Value>> =
        serde_json::from_str(include_str!("tool_specs.json")).expect("valid tool specs");
    let spec = |tool: Value| ToolSpec {
        name: tool["name"].as_str().expect("tool name").to_owned(),
        description: tool["description"]
            .as_str()
            .expect("description")
            .to_owned(),
        parameters: tool["parameters"].clone(),
    };
    groups
        .into_iter()
        .map(|(group, tools)| (group, tools.into_iter().map(spec).collect()))
        .collect()
});

pub(super) fn group(name: &str) -> &'static [ToolSpec] {
    GROUPS.get(name).map(Vec::as_slice).unwrap_or_default()
}

pub(super) fn is_in_group(tool: &str, name: &str) -> bool {
    group(name).iter().any(|spec| spec.name == tool)
}

/// Refused in background runs, where nobody can confirm them.
pub(super) fn is_destructive(tool: &str) -> bool {
    tool == "delete_block"
}

/// The Google tools that the granted scopes allow.
pub(super) fn google(connection: &GoogleConnection) -> impl Iterator<Item = &'static ToolSpec> {
    let has = |scope| connection.has_scope(scope);
    [
        ("gmail", has(SCOPE_GMAIL_READ)),
        ("calendar", has(SCOPE_CALENDAR_EVENTS)),
        ("free_busy", has(SCOPE_CALENDAR_FREEBUSY)),
        ("sheets", has(SCOPE_SHEETS)),
        ("slides", has(SCOPE_SLIDES)),
        ("drive", has(SCOPE_DRIVE) || has(SCOPE_DOCS)),
    ]
    .into_iter()
    .filter(|(_, granted)| *granted)
    .flat_map(|(name, _)| group(name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolKind {
    /// Changes the open document.
    Editing,
    /// From the external MCP connector with this slug.
    Mcp(String),
    Builtin,
}

pub fn classify_tool(name: &str) -> ToolKind {
    let edits = ["editing", "image", "mindmap"];
    if edits.iter().any(|group| is_in_group(name, group)) {
        return ToolKind::Editing;
    }
    match split_qualified(name) {
        Some((connector, _)) => ToolKind::Mcp(connector.to_owned()),
        None => ToolKind::Builtin,
    }
}
