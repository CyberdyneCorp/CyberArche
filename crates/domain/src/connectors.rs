//! External MCP connector aggregate (external-mcp-connectors spec).

use crate::error::{DomainError, DomainResult};
use crate::ids::{ConnectorId, DocumentId, TenantId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};

/// Separates the connector slug from the tool name. Both sides must be valid in
/// MCP and LLM tool names.
pub const NAMESPACE_SEPARATOR: &str = "__";

pub fn slugify(name: &str) -> DomainResult<String> {
    let mut slug = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
            slug.push(c);
        } else if !slug.ends_with('\0') {
            slug.push('\0'); // one replacement per run of other characters
        }
    }
    let slug = slug.replace('\0', "-").trim_matches('-').to_owned();
    if slug.is_empty() {
        return Err(DomainError::validation(
            "connector name must contain letters or digits",
        ));
    }
    Ok(slug)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connector {
    pub id: ConnectorId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    /// Namespace prefix for its tools.
    pub slug: String,
    pub endpoint: String,
    pub enabled: bool,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    /// `None` is active on every document of the workspace.
    pub document_id: Option<DocumentId>,
}

impl Connector {
    pub fn active_for(&self, document_id: &DocumentId) -> bool {
        self.document_id
            .as_ref()
            .is_none_or(|own| own == document_id)
    }

    pub fn qualified(&self, tool_name: &str) -> String {
        format!("{}{NAMESPACE_SEPARATOR}{tool_name}", self.slug)
    }
}

/// `(connector_slug, tool_name)` when the name is connector-qualified.
pub fn split_qualified(qualified: &str) -> Option<(&str, &str)> {
    qualified
        .split_once(NAMESPACE_SEPARATOR)
        .filter(|(slug, tool)| !slug.is_empty() && !tool.is_empty())
}
