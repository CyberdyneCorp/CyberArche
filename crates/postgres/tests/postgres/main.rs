//! Repository tests against a real PostgreSQL, named by `TEST_DATABASE_URL`.
#![allow(clippy::unwrap_used)]

mod access_changes;
mod access_relay;
mod agent_records;
mod empty_database;
mod migrations;
mod notification_records;
mod port_contracts;
mod postgres_agent_memory;
mod postgres_collections;
mod postgres_inferred_links;
mod postgres_ingestions;
mod postgres_repositories;
mod reports;
mod sharing_records;
mod support;
mod update_log;
