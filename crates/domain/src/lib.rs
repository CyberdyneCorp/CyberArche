//! Pure domain layer: entities, value objects and policies. No I/O.

pub mod agent_persona;
pub mod annotations;
pub mod api_keys;
pub mod blocks;
pub mod collections;
pub mod connectors;
pub mod documents;
pub mod error;
pub mod folders;
pub mod formula;
pub mod google_workspace;
pub mod ids;
pub mod markdown_blocks;
pub mod memberships;
pub mod notifications;
pub mod placement;
pub mod push;
pub mod pydatetime;
pub mod pyvalue;
pub mod relationship_model;
pub mod relationships;
pub mod rollup;
pub mod scheduled_agents;
pub mod sharing;
pub mod skills;
pub mod snapshots;
pub mod teamspaces;
pub mod templates;
mod text;
pub mod workspaces;

pub use error::{DomainError, DomainResult};
