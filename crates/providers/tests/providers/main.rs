//! The adapters against local servers that stand in for the real services.
#![allow(clippy::unwrap_used)]

mod auth;
mod auth_gateway;
mod fake_pyloros;
mod google_client;
mod imagegen;
mod interpreter;
mod llm_adapters;
mod mcp_client;
mod meetings;
mod notifications;
mod org_directory;
mod push;
mod rag_adapter;
#[path = "../../../application/tests/use_cases/random_rows.rs"]
mod random_rows;
mod relationships;
mod relationships_contract;
mod ssrf_guard;
mod support;
mod web_media_adapter;
