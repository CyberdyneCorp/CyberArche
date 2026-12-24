//! Typed identifiers. IDs are opaque strings minted by an id adapter.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! ids {
    ($($name:ident),+ $(,)?) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

ids!(
    TenantId,
    UserId,
    WorkspaceId,
    TeamspaceId,
    FolderId,
    DocumentId,
    CollectionId,
    BlockId,
    SnapshotId,
    ShareLinkId,
    AgentRunId,
    ConnectorId,
    NotificationId,
    TemplateId,
    CustomInstructionsId,
    AgentMemoryId,
    AgentSkillId,
    ScheduledAgentTaskId,
    AgentTaskRunId,
    GoogleConnectionId,
);
