//! Settings alone select the adapters (architecture-quality spec).

use crate::empty_database::EmptyDatabase;
use crate::support::{settings, with_tokens};
use cyberarche_application::memory::{MemoryBus, MemoryQueue};
use cyberarche_application::ports::telemetry::{Clock, IdGenerator};
use cyberarche_platform::{SystemClock, UuidIds};
use cyberarche_server::{Chosen, Container, Overrides};
use std::sync::Arc;

const KEY: &str = "super-key-that-is-long-enough-32ch";
const AUTH: [(&str, &str); 3] = [
    ("auth_base_url", "https://auth.test"),
    ("auth_client_id", "cid"),
    ("auth_client_secret", "secret"),
];

async fn build(changes: &[(&str, &str)]) -> Container {
    Container::build(&settings(changes), with_tokens())
        .await
        .unwrap()
}

async fn chosen(changes: &[(&str, &str)]) -> Chosen {
    build(changes).await.chosen
}

async fn failure(changes: &[(&str, &str)], overrides: Overrides) -> String {
    let built = Container::build(&settings(changes), overrides).await;
    built.err().expect("no container").to_string()
}

/// Real credentials must never be stored in the clear (security audit F-001).
#[tokio::test]
async fn secret_box_fails_closed_on_postgres_without_key() {
    let error = failure(&[("backend", "postgres")], with_tokens()).await;
    assert!(error.contains("connector_secret_key"), "{error}");
}

#[tokio::test]
async fn secret_box_allows_naive_only_on_memory_backend() {
    assert_eq!(chosen(&[]).await.secrets, "unencrypted");
}

#[tokio::test]
async fn secret_box_selected_by_config() {
    let container = build(&[("connector_secret_key", KEY)]).await;
    assert_eq!(container.chosen.secrets, "fernet");
    let secrets = &container.services.secrets;
    let encrypted = secrets.encrypt("s");
    assert_eq!(secrets.decrypt(&encrypted).unwrap(), "s");
}

#[tokio::test]
async fn llm_provider_selected_by_config() {
    let anthropic = [("llm_provider", "anthropic"), ("llm_api_key", "k")];
    assert_eq!(chosen(&anthropic).await.llm, "anthropic");
    let local = [
        ("llm_provider", "local"),
        ("llm_base_url", "http://ollama.local/v1"),
    ];
    assert_eq!(chosen(&local).await.llm, "openai-compatible");
}

#[tokio::test]
async fn openai_provider_uses_the_responses_api_only_at_openai_itself() {
    let openai = [("llm_provider", "openai"), ("llm_api_key", "k")];
    assert_eq!(chosen(&openai).await.llm, "openai");
    let elsewhere = [
        ("llm_provider", "openai"),
        ("llm_api_key", "k"),
        ("llm_base_url", "https://llm.test/v1"),
    ];
    assert_eq!(chosen(&elsewhere).await.llm, "openai-compatible");
}

#[tokio::test]
async fn llm_defaults_to_scripted_fake_when_unconfigured() {
    assert_eq!(chosen(&[]).await.llm, "none");
}

#[tokio::test]
async fn shared_infra_defaults_to_single_process_implementations() {
    let chosen = chosen(&[]).await;
    assert_eq!(chosen.storage, "memory");
    assert_eq!(chosen.blobs, "memory");
    assert_eq!(chosen.queue, "memory");
    assert_eq!(chosen.bus, "memory");
}

#[tokio::test]
async fn filesystem_blobs_selected_by_config() {
    let directory = tempfile::tempdir().unwrap();
    let blobs = directory.path().join("blobs");
    let changes = [("blob_dir", blobs.to_str().unwrap())];
    assert_eq!(chosen(&changes).await.blobs, "files");
}

/// Connecting happens at the first use.
#[tokio::test]
async fn redis_shared_infra_selected_by_config() {
    let chosen = chosen(&[("redis_url", "redis://localhost:6399/0")]).await;
    assert_eq!(chosen.queue, "redis");
    assert_eq!(chosen.bus, "redis");
}

#[test]
fn system_clock_and_uuid_ids() {
    let drift = chrono::Utc::now() - SystemClock.now();
    assert!(drift.num_seconds().abs() < 5);
    let (first, second) = (UuidIds.new_id(), UuidIds.new_id());
    assert_ne!(first, second);
    assert_eq!(first.len(), 32);
}

#[tokio::test]
async fn missing_auth_config_without_injected_token_port_raises() {
    let error = failure(&[], Overrides::default()).await;
    assert!(error.contains("auth_base_url is required"), "{error}");
}

#[tokio::test]
async fn auth_stack_built_from_config() {
    let container = Container::build(&settings(&AUTH), Overrides::default()).await;
    let container = container.unwrap();
    assert!(container.service_tokens.is_some());
    assert!(container.authorization.is_some());
    assert!(container.auth_gateway.is_some());
    assert!(container.services.directory.is_some());
}

/// Regression: a fixed name went out of date when the identity provider changed
/// it, and locked everyone out (incident of 2026-07-17).
#[test]
fn expected_issuer_defaults_to_the_auth_base_url() {
    let derived = settings(&[("auth_base_url", "https://auth.test/")]);
    assert_eq!(derived.auth.issuer.as_deref(), Some("https://auth.test"));
    let explicit = [
        ("auth_base_url", "https://auth.test"),
        ("auth_issuer", "custom"),
    ];
    let explicit = settings(&explicit);
    assert_eq!(explicit.auth.issuer.as_deref(), Some("custom"));
}

#[tokio::test]
async fn injected_token_port_still_gets_api_key_seam() {
    let container = build(&[]).await;
    let error = container.tokens.verify("cak_unknown").await.unwrap_err();
    assert!(error.to_string().contains("api key"), "{error}");
    assert!(container.service_tokens.is_none());
    assert!(container.authorization.is_none());
    assert!(container.auth_gateway.is_none());
}

#[tokio::test]
async fn rag_defaults_to_in_memory_fake() {
    assert_eq!(chosen(&[]).await.rag, "memory");
}

#[tokio::test]
async fn rag_adapter_selected_by_config_with_api_token() {
    let changes = [
        ("rag_base_url", "https://rag.test"),
        ("rag_api_token", "tok"),
    ];
    assert_eq!(chosen(&changes).await.rag, "cyberdyne");
}

#[tokio::test]
async fn rag_adapter_falls_back_to_service_token() {
    let changes = [&AUTH[..], &[("rag_base_url", "https://rag.test")]].concat();
    let container = Container::build(&settings(&changes), Overrides::default()).await;
    assert_eq!(container.unwrap().chosen.rag, "cyberdyne");
}

#[tokio::test]
async fn rag_without_token_or_credentials_raises() {
    let error = failure(&[("rag_base_url", "https://rag.test")], with_tokens()).await;
    assert!(error.contains("RAG needs"), "{error}");
}

#[tokio::test]
async fn optional_tool_adapters_disabled_by_default() {
    let services = build(&[]).await.services;
    assert!(services.images.is_none());
    assert!(services.code.is_none());
    assert!(services.meetings.is_none());
    assert!(services.web_media.is_none());
    assert!(services.google.is_none());
    assert!(services.channels.is_empty());
}

#[tokio::test]
async fn optional_tool_adapters_selected_by_config() {
    let optional = [
        ("image_api_key", "ik"),
        ("interpreter_url", "https://interp.test"),
        ("meetings_url", "https://meet.test"),
        ("dao_url", "https://dao.test"),
        ("google_client_id", "gid"),
        ("google_client_secret", "gsecret"),
        ("google_redirect_uri", "https://app.test/callback"),
        ("notification_webhook_url", "https://hook.test"),
    ];
    let changes = [&AUTH[..], &optional].concat();
    let container = Container::build(&settings(&changes), Overrides::default()).await;
    let services = container.unwrap().services;
    assert!(services.images.is_some());
    assert!(services.code.is_some());
    assert!(services.meetings.is_some());
    assert!(services.web_media.is_some());
    assert!(services.google.is_some());
    assert_eq!(services.channels.len(), 1);
}

#[tokio::test]
async fn web_media_wired_into_the_container() {
    let container = build(&[("dao_url", "https://dao.test")]).await;
    assert!(container.services.web_media.is_some());
}

#[tokio::test]
async fn injected_queue_and_peer_bus_win_over_built_ones() {
    let overrides = Overrides {
        queue: Some(Arc::new(MemoryQueue::default())),
        bus: Some(Arc::new(MemoryBus::default())),
        ..with_tokens()
    };
    let settings = settings(&[("redis_url", "redis://localhost:6399/0")]);
    let chosen = Container::build(&settings, overrides).await.unwrap().chosen;
    assert_eq!(chosen.queue, "injected");
    assert_eq!(chosen.bus, "injected");
}

#[tokio::test]
async fn postgres_backend_selected_by_config() {
    let Some(database) = EmptyDatabase::create().await else {
        return;
    };
    let changes = [
        ("backend", "postgres"),
        ("database_url", database.url.as_str()),
        ("connector_secret_key", KEY),
    ];
    let container = build(&changes).await;
    assert_eq!(container.chosen.storage, "postgres");
    assert_eq!(container.chosen.secrets, "fernet");
    container.close().await;
    let workspaces = &container.repositories.workspaces;
    let after = workspaces.get(&"acme".into(), &"w".into()).await;
    assert!(after.unwrap_err().to_string().contains("closed"));
}
