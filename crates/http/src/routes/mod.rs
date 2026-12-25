//! The routes, in one module per part of the API.

mod agent;
mod agent_skills;
mod annotations;
mod api_keys;
mod auth;
mod collections;
mod connectors;
mod documents;
mod files;
mod folder_sharing;
mod folders;
mod google;
mod knowledge;
mod meetings;
mod notifications;
mod org;
mod persona;
mod scheduled_agents;
mod sharing;
mod snapshots;
mod teamspaces;
mod templates;
mod workspaces;

use crate::ApiState;
use axum::http::header::{CONTENT_TYPE, HeaderName};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

pub fn all() -> Router<ApiState> {
    let modules = [
        agent::routes(),
        agent_skills::routes(),
        annotations::routes(),
        api_keys::routes(),
        auth::routes(),
        collections::routes(),
        connectors::routes(),
        documents::routes(),
        files::routes(),
        folder_sharing::routes(),
        folders::routes(),
        google::routes(),
        knowledge::routes(),
        meetings::routes(),
        notifications::routes(),
        org::routes(),
        persona::routes(),
        scheduled_agents::routes(),
        sharing::routes(),
        snapshots::routes(),
        teamspaces::routes(),
        templates::routes(),
        workspaces::routes(),
    ];
    let general = Router::new()
        .route("/api/v1/health", get(health))
        .route("/openapi.json", get(description));
    modules.into_iter().fold(general, Router::merge)
}

/// The description of this API for clients. It is a file, so changes to the
/// routes have to be made there too; a test compares its paths with the routes.
async fn description() -> ([(HeaderName, &'static str); 1], &'static str) {
    let json = [(CONTENT_TYPE, "application/json")];
    (json, include_str!("../../openapi.json"))
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok"}))
}
