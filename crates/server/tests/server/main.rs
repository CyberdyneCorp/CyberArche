//! The whole service, over HTTP, WebSocket and MCP.
#![allow(clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../../../postgres/tests/postgres/empty_database.rs"]
mod empty_database;
#[allow(dead_code)]
mod pyloros;
mod support;
#[allow(dead_code)]
#[path = "../../../providers/tests/providers/support.rs"]
mod upstream;

mod access_by_graph;
mod access_comparison;
mod access_queries;
mod access_relay;
mod access_setup;
mod agent;
mod agent_persona;
mod agent_skills;
mod annotations;
mod api_keys;
mod auth_gateway;
mod bootstrap;
mod collections;
mod connectors;
mod document_import;
mod documents;
mod files;
mod folder_sharing;
mod folders;
mod google_workspace;
mod health;
mod http_api;
mod integration_live;
mod integration_rag_live;
mod knowledge;
mod mcp_proxy_redirect;
mod mcp_server;
mod mcp_service_config;
mod notifications;
mod openapi;
mod org_directory;
mod push;
mod replicas;
mod scheduled_agents;
mod security_hardening;
mod sharing;
mod simultaneous_moves;
mod teamspaces;
mod templates;
mod unreliable_links;
mod wiring;
mod workspace_members;
mod ws_relay;
