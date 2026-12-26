use anyhow::{Context, Result, bail};
use cyberarche_server::{
    Container, Environment, Overrides, Settings, access_setup, api, mcp, queue_all_access, serve,
    start_access_comparison, start_access_relay, start_schedulers, verify_access, work,
};
use std::io::{IsTerminal, stderr};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

const USAGE: &str = "usage: cyberarche <command>

commands:
  api           serve the REST API and realtime collaboration
  mcp           serve the MCP tools
  workers       run queued jobs
  migrate       bring the database up to date
  health <url>  fail unless the URL answers with success
  access setup [--check]
                install the relationship model in the identity service, or only
                check it and the permissions of the service client
  access sync   queue the access to everything, for the workers to bring the
                relationships in the identity service in line with it
  access verify compare the access that both give for everybody and everything";

const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);

const WORKER_BLOB_DIR: &str = "./data/blobs";

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(stderr().is_terminal())
        .with_writer(stderr)
        .init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["api"] => run_api().await,
        ["mcp"] => run_mcp().await,
        ["workers"] => run_workers().await,
        ["migrate"] => migrate().await,
        ["health", url] => health(url).await,
        ["access", "setup"] => set_up_access(Setup::Install).await,
        ["access", "setup", "--check"] => set_up_access(Setup::Check).await,
        ["access", "sync"] => sync_access().await,
        ["access", "verify"] => verify().await,
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

/// Completes when the process is asked to stop.
fn stop_signal() -> Result<impl Future<Output = ()> + Send + 'static> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}

async fn listen(host: &str, port: u16) -> Result<TcpListener> {
    let listener = TcpListener::bind((host, port)).await;
    let listener = listener.with_context(|| format!("cannot listen on {host}:{port}"))?;
    tracing::info!("listening on {}", listener.local_addr()?);
    Ok(listener)
}

async fn run_api() -> Result<()> {
    let settings = Settings::load()?;
    let container = Container::build(&settings, Overrides::default()).await?;
    let app = api(&settings, &container)?;
    let listener = listen(&settings.api_host, settings.api_port).await?;
    let schedulers = start_schedulers(&settings, &container.cases);
    let comparison = start_access_comparison(&settings, &container);
    let served = serve(listener, app, stop_signal()?).await;
    drop((schedulers, comparison));
    container.close().await;
    served
}

async fn run_mcp() -> Result<()> {
    let settings = Settings::load()?;
    let container = Container::build(&settings, Overrides::default()).await?;
    let app = mcp(&settings, &container);
    let listener = listen(&settings.mcp_host, settings.mcp_port).await?;
    let comparison = start_access_comparison(&settings, &container);
    let served = serve(listener, app, stop_signal()?).await;
    drop(comparison);
    container.close().await;
    served
}

async fn run_workers() -> Result<()> {
    let mut settings = Settings::load()?;
    if settings.blob_dir.is_empty() {
        // Jobs name files that another process stored.
        settings.blob_dir = WORKER_BLOB_DIR.to_owned();
    }
    let container = Container::build(&settings, Overrides::default()).await?;
    tracing::info!("worker started");
    let relay = start_access_relay(&settings, &container);
    let comparison = start_access_comparison(&settings, &container);
    work(&container, stop_signal()?).await;
    drop((relay, comparison));
    container.close().await;
    Ok(())
}

async fn migrate() -> Result<()> {
    let variables = Environment::load()?;
    let url = ["DATABASE_URL", "CYBERARCHE_DATABASE_URL"]
        .into_iter()
        .find_map(|name| variables.optional(name))
        .context("DATABASE_URL (or CYBERARCHE_DATABASE_URL) is required")?;
    let applied = cyberarche_postgres::migrate(&url).await;
    for name in applied.map_err(|error| anyhow::anyhow!("{error:#}"))? {
        println!("applied {name}");
    }
    println!("migrations up to date");
    Ok(())
}

/// For container health checks, so that the image needs no other program.
async fn health(url: &str) -> Result<()> {
    let http = cyberarche_providers::client(HEALTH_TIMEOUT);
    let http = http.map_err(|error| anyhow::anyhow!("{error:#}"))?;
    http.get(url).send().await?.error_for_status()?;
    Ok(())
}

async fn sync_access() -> Result<()> {
    let settings = Settings::load()?;
    let queued = queue_all_access(&settings).await?;
    println!("queued {queued} objects that were not queued yet");
    if !settings.access_sync {
        println!("they wait until the workers run with CYBERARCHE_ACCESS_SYNC_ENABLED=true");
    }
    Ok(())
}

async fn verify() -> Result<()> {
    let found = verify_access(&Settings::load()?).await?;
    if found.queued > 0 {
        bail!(
            "{} objects are queued, so nothing is compared",
            found.queued
        );
    }
    println!(
        "{} people, {} objects: compared {} pairs in their workspaces and {} elsewhere",
        found.people, found.objects, found.pairs, found.pairs_elsewhere
    );
    for user in &found.not_accounts {
        println!("not compared, because the id is no UUID: user {user}");
    }
    for (user, difference) in &found.differences {
        println!("different: user {user}, {difference}");
    }
    for (problem, pairs) in [
        ("no answer", &found.unanswered),
        ("still changing", &found.unsettled),
    ] {
        for (user, object) in pairs {
            println!(
                "{problem}: user {user}, {} {}",
                object.kind.as_str(),
                object.id
            );
        }
    }
    if found.unread > 0 {
        println!(
            "no answer: the relationships of {} objects could not be read",
            found.unread
        );
    }
    if found.is_cut_short {
        println!("ended early, because of too many problems");
    }
    if !found.is_passed() {
        bail!("the local rules and the relationships do not give the same access");
    }
    println!("no differences");
    Ok(())
}

enum Setup {
    Install,
    Check,
}

async fn set_up_access(setup: Setup) -> Result<()> {
    let access = access_setup(&Settings::load()?)?;
    let problems = match setup {
        Setup::Install => access.install().await,
        Setup::Check => access.check().await,
    };
    for problem in &problems {
        println!("{problem}");
    }
    if !problems.is_empty() {
        bail!("relationships are not ready");
    }
    println!("relationships are ready");
    Ok(())
}
