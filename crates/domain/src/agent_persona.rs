//! Agent instructions and memory (ai-agent spec), both isolated per tenant.

use crate::ids::{AgentMemoryId, CustomInstructionsId, TenantId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};
use regex::RegexSet;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomInstructions {
    pub id: CustomInstructionsId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    /// `None` is the shared workspace layer; a user sees only their own.
    pub user_id: Option<UserId>,
    pub instructions: String,
    pub updated_by: UserId,
    pub updated_at: DateTime<Utc>,
}

/// A durable note the agent recalls in a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMemory {
    pub id: AgentMemoryId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub text: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

static SECRET_PATTERNS: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"sk-[A-Za-z0-9_-]{16,}",
        r"AKIA[0-9A-Z]{16}",
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r"\bghp_[A-Za-z0-9]{20,}",
        r"\bcak_[A-Za-z0-9]{20,}",
        r"(?i)\b(?:password|passwd|secret|api[_-]?key|token)\s*[:=]\s*\S+",
        r"eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
    ])
    .expect("valid secret patterns")
});

/// Whether the text holds an obvious credential, which must not be remembered.
/// This blocks common leaks; it is not a full scanner.
pub fn looks_like_secret(text: &str) -> bool {
    SECRET_PATTERNS.is_match(text)
}
