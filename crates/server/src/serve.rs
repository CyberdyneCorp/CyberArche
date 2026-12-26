//! The roles of a process.

use crate::container::Container;
use crate::settings::Settings;
use anyhow::Result;
use axum::Router;
use cyberarche_application::jobs::{JobRunner, register_knowledge_jobs};
use cyberarche_http::{ApiState, DocumentPeers, HttpSettings, PING_INTERVAL};
use cyberarche_mcp::{McpServer, allowed_hosts};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// Containers are killed 10 seconds after they are told to stop.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(8);

/// The REST API and the realtime relay.
pub fn api(settings: &Settings, container: &Container) -> Result<Router> {
    Ok(cyberarche_http::router(api_state(settings, container))?)
}

pub fn api_state(settings: &Settings, container: &Container) -> ApiState {
    let access_graph = container.services.access_graph.as_ref();
    ApiState {
        cases: container.cases.clone(),
        tokens: container.tokens.clone(),
        auth_gateway: container.auth_gateway.clone(),
        peers: Arc::new(DocumentPeers::new(container.services.bus.clone())),
        settings: Arc::new(HttpSettings {
            cors_origins: settings.cors_origins.clone(),
            rag_webhook_secret: settings.rag_webhook_secret.clone(),
            push_public_key: settings.push_vapid_public_key.clone(),
        }),
        access_news: access_graph.map(|graph| graph.news.clone()),
        ping_interval: PING_INTERVAL,
    }
}

pub fn mcp(settings: &Settings, container: &Container) -> Router {
    let server = McpServer {
        cases: container.cases.clone(),
        tokens: container.tokens.clone(),
        web_media: container.services.web_media.clone(),
    };
    let hosts = allowed_hosts(&settings.mcp_allowed_hosts, settings.mcp_port);
    cyberarche_mcp::router(server, hosts)
}

/// Answers requests until `stop` completes. Requests in progress then have a
/// few seconds to finish; realtime connections never would.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    stop: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let (stopping, stopped) = oneshot::channel();
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        stop.await;
        tracing::info!("stopping");
        let _ = stopping.send(());
    });
    let limit = async {
        let _ = stopped.await;
        tokio::time::sleep(SHUTDOWN_LIMIT).await;
    };
    tokio::select! {
        served = server.into_future() => served?,
        () = limit => tracing::warn!("stopped with requests in progress"),
    }
    Ok(())
}

/// Runs queued jobs until `stop` completes.
pub async fn work(container: &Container, stop: impl Future<Output = ()>) {
    let mut runner = JobRunner::new(container.services.queue.clone());
    let knowledge = container.cases.knowledge.clone();
    register_knowledge_jobs(&mut runner, knowledge, container.services.blobs.clone());
    tokio::select! {
        () = runner.run_forever() => {}
        () = stop => tracing::info!("stopping"),
    }
}
