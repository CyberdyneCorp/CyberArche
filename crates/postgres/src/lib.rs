//! PostgreSQL adapters. They only map rows to aggregates.
//!
//! Every query names its tenant; row-level security in the schema stands behind
//! that as a second defence.

mod access_changes;
mod agent_memory;
mod agent_runs;
mod annotations;
mod api_keys;
mod collection_reminders;
mod collections;
mod connectors;
mod database;
mod documents;
mod folders;
mod google_connections;
mod inferred_links;
mod ingestions;
mod memberships;
mod migrations;
mod notifications;
mod push_subscriptions;
mod scheduled_agents;
mod sharing;
mod skills;
mod snapshots;
mod teamspaces;
mod templates;
mod update_log;
mod workspaces;

pub use database::Database;
pub use migrations::migrate;

macro_rules! repositories {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone)]
        pub struct $name(pub Database);
    )+};
}

repositories!(
    PostgresAccessChanges,
    PostgresAgentMemories,
    PostgresAgentRuns,
    PostgresAgentSkills,
    PostgresAnnotations,
    PostgresApiKeys,
    PostgresCollections,
    PostgresComments,
    PostgresConnectors,
    PostgresCustomInstructions,
    PostgresDocuments,
    PostgresFavorites,
    PostgresFolders,
    /// Tokens are stored encrypted, and are read only through `read_tokens`.
    PostgresGoogleConnections,
    PostgresInferredLinks,
    PostgresIngestions,
    PostgresMemberships,
    PostgresNotificationPreferences,
    PostgresNotifications,
    PostgresPushSubscriptions,
    /// Holds the last date each reminder fired for, so a new date arms it again.
    PostgresReminderState,
    PostgresScheduledAgents,
    PostgresShareLinks,
    PostgresSnapshots,
    PostgresTeamspaces,
    PostgresTemplates,
    PostgresUpdateLog,
    PostgresWorkspaces,
);
