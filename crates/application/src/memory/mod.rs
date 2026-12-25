//! In-memory adapters: the reference behaviour for every port, used by tests and
//! by the `memory` backend.

mod access_changes;
mod agent;
mod annotations;
mod collections;
mod connectors;
mod content;
mod documents;
mod google_workspace;
mod identity;
mod knowledge;
mod llm;
mod notifications;
mod relationships;
mod services;
mod sharing;
mod spaces;
mod table;
mod telemetry;

pub use access_changes::MemoryAccessChanges;
pub use agent::{
    MemoryAgentMemories, MemoryAgentRuns, MemoryAgentSkills, MemoryCustomInstructions,
    MemoryScheduledAgents,
};
pub use annotations::MemoryAnnotations;
pub use collections::{MemoryCollections, MemoryReminderState};
pub use connectors::{McpCall, MemoryApiKeys, MemoryConnectors, NaiveSecretBox, ScriptedMcpClient};
pub use content::{
    MemoryBlobs, MemoryBus, MemoryInferredLinks, MemorySnapshots, MemoryTemplates, MemoryUpdateLog,
};
pub use documents::{MemoryDocuments, MemoryMemberships, MemoryWorkspaces};
pub use google_workspace::{MemoryGoogleConnections, ScriptedGoogle};
pub use identity::{MemoryDirectory, StaticTokens};
pub use knowledge::{MemoryIngestions, MemoryQueue, MemoryRag};
pub use llm::ScriptedLlm;
pub use notifications::{MemoryNotifications, MemoryPreferences, MemoryPushSubscriptions};
pub use relationships::MemoryRelationships;
pub use services::{ScriptedCode, ScriptedImages, ScriptedMeetings, ScriptedWebMedia};
pub use sharing::{MemoryComments, MemoryShareLinks};
pub use spaces::{MemoryFavorites, MemoryFolders, MemoryTeamspaces};
pub use telemetry::{FixedClock, SequentialIds};
