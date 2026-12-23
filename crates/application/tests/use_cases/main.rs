//! Use-case tests, one module per Python test file and with the same test names,
//! so `scripts/parity/test_manifest.py` can match them.
#![allow(clippy::unwrap_used)]

mod agent;
mod agent_persona;
mod agent_skills;
mod api_keys;
mod broken_documents;
mod collections;
mod collections_formula;
mod collections_relations_rollups;
mod collections_reminders;
mod connectors;
mod document_import;
mod documents;
mod folders;
mod google_workspace;
mod jobs;
mod knowledge;
mod links;
mod meeting_notes;
mod notifications;
mod org_directory;
mod push;
mod realtime;
mod scheduled_agents;
mod search;
mod sharing;
mod snapshots;
mod teamspaces;
mod templates;
mod workspace_chat;
mod workspace_members;
mod workspaces;
mod world;
