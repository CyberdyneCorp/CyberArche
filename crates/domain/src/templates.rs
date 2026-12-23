//! Page templates (templates spec): a saved block tree, reusable per workspace.

use crate::ids::{TemplateId, TenantId, UserId, WorkspaceId};
use chrono::{DateTime, Utc};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub id: TemplateId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub content: Vec<Value>,
}
