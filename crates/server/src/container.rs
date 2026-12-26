//! The composition root: the only place that knows every adapter. All roles
//! build the same container.

use crate::access::{access_comparison, access_graph};
use crate::settings::{Backend, Settings};
use anyhow::{Result, anyhow, bail};
use chrono::Duration;
use cyberarche_application::assembly::{Repositories, Services};
use cyberarche_application::ports::bus::PeerBus;
use cyberarche_application::ports::code_exec::CodeExecution;
use cyberarche_application::ports::google_workspace::GoogleWorkspace;
use cyberarche_application::ports::identity::{
    AuthGateway, Authorization, Directory, ServiceTokens, TokenVerifier,
};
use cyberarche_application::ports::images::ImageGeneration;
use cyberarche_application::ports::llm::Llm;
use cyberarche_application::ports::mcp::{McpClient, SecretBox};
use cyberarche_application::ports::meetings::Meetings;
use cyberarche_application::ports::notifications::{
    NotificationChannel, PushSubscriptionRepository,
};
use cyberarche_application::ports::queue::TaskQueue;
use cyberarche_application::ports::rag::Rag;
use cyberarche_application::ports::storage::BlobStorage;
use cyberarche_application::ports::telemetry::{Clock, IdGenerator};
use cyberarche_application::ports::web_media::WebMedia;
use cyberarche_application::use_cases::api_keys::CompositeTokenVerifier;
use cyberarche_application::{AppError, UseCases, memory};
use cyberarche_crdt::YrsEngine;
use cyberarche_extraction::LocalFileExtractor;
use cyberarche_platform::{
    FernetSecretBox, FileBlobs, RedisBus, RedisClient, RedisTaskQueue, SystemClock, UuidIds,
};
use cyberarche_postgres::{self as postgres, Database};
use cyberarche_providers::{
    Anthropic, CyberdyneDirectory, CyberdyneGateway, CyberdyneInterpreter, CyberdyneRag,
    Cyberflies, DaoBackend, GoogleClient, GoogleHosts, HttpMcpClient, IMAGE_TIMEOUT,
    IamAuthorization, JwksTokenVerifier, OpenAiCompatible, OpenAiImages, OpenAiResponses,
    READ_TIMEOUT, RESPONSES_TIMEOUT, SharedCredentials, StaticToken, VapidKey, WebPush, Webhook,
};
use std::sync::Arc;

const DEFAULT_PUSH_SUBJECT: &str = "mailto:push@cyberarche";

/// Adapters that replace the configured ones, for tests.
#[derive(Clone, Default)]
pub struct Overrides {
    pub tokens: Option<Arc<dyn TokenVerifier>>,
    pub rag: Option<Arc<dyn Rag>>,
    pub llm: Option<Arc<dyn Llm>>,
    pub images: Option<Arc<dyn ImageGeneration>>,
    pub code: Option<Arc<dyn CodeExecution>>,
    pub meetings: Option<Arc<dyn Meetings>>,
    pub web_media: Option<Arc<dyn WebMedia>>,
    pub google: Option<Arc<dyn GoogleWorkspace>>,
    pub mcp_client: Option<Arc<dyn McpClient>>,
    pub bus: Option<Arc<dyn PeerBus>>,
    pub queue: Option<Arc<dyn TaskQueue>>,
    pub directory: Option<Arc<dyn Directory>>,
}

/// Names the adapters in use. It is logged at startup, where a missing setting
/// would otherwise go unnoticed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chosen {
    pub storage: &'static str,
    pub secrets: &'static str,
    pub blobs: &'static str,
    pub queue: &'static str,
    pub bus: &'static str,
    pub llm: &'static str,
    pub rag: &'static str,
}

const INJECTED: &str = "injected";
const IN_MEMORY: &str = "memory";

pub struct Container {
    pub cases: Arc<UseCases>,
    pub repositories: Repositories,
    pub services: Services,
    /// Accepts API keys as well as the tokens of the identity provider.
    pub tokens: Arc<dyn TokenVerifier>,
    pub service_tokens: Option<Arc<dyn ServiceTokens>>,
    pub authorization: Option<Arc<dyn Authorization>>,
    pub auth_gateway: Option<Arc<dyn AuthGateway>>,
    pub chosen: Chosen,
    database: Option<Database>,
}

type Http = cyberarche_providers::HttpClient;

/// An adapter and its name.
type Named<T> = (Arc<T>, &'static str);

fn named<T: ?Sized>(
    injected: Option<Arc<T>>,
    build: impl FnOnce() -> Result<Named<T>>,
) -> Result<Named<T>> {
    injected.map_or_else(build, |adapter| Ok((adapter, INJECTED)))
}

impl Container {
    pub async fn build(settings: &Settings, overrides: Overrides) -> Result<Self> {
        // Fails when one is installed already, which is just as good.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = cyberarche_providers::client(READ_TIMEOUT).map_err(failure)?;
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let identity = identity(settings, &http, &overrides, clock.clone())?;
        let (secrets, secrets_name) = secret_box(settings)?;
        let (rag, rag_name) = named(overrides.rag, || {
            rag(settings, &http, identity.service_tokens.clone())
        })?;
        let (llm, llm_name) = named(overrides.llm, || llm(settings, &http))?;
        let (blobs, blobs_name) = blobs(settings)?;
        let redis = redis(settings)?;
        let (queue, queue_name) = named(overrides.queue, || Ok(queue(redis.clone())))?;
        let (bus, bus_name) = named(overrides.bus, || Ok(bus(redis)))?;

        let (repositories, database) = repositories(settings, clock.clone()).await?;
        let allow_private_networks = settings.backend != Backend::Postgres;
        let mcp_client = match overrides.mcp_client {
            Some(client) => client,
            None => Arc::new(HttpMcpClient::new(allow_private_networks).map_err(failure)?),
        };
        let access_comparison = access_comparison(settings, &repositories)?;
        let ids: Arc<dyn IdGenerator> = Arc::new(UuidIds);
        let access_graph = access_graph(
            settings,
            &repositories,
            clock.clone(),
            ids.clone(),
            bus.clone(),
        )?;
        let services = Services {
            clock: clock.clone(),
            ids,
            engine: Arc::new(YrsEngine),
            extractor: Arc::new(LocalFileExtractor),
            blobs,
            queue,
            bus,
            secrets,
            llm,
            model_name: settings.llm.model.clone(),
            rag,
            mcp_client,
            directory: identity.directory,
            images: or_build(overrides.images, || images(settings))?,
            code: or_build(overrides.code, || {
                interpreter(settings, &http, identity.service_tokens.clone())
            })?,
            meetings: or_build(overrides.meetings, || meetings(settings, &http))?,
            web_media: or_build(overrides.web_media, || web_media(settings, &http))?,
            google: or_build(overrides.google, || google(settings, &http))?,
            channels: channels(settings, &http, repositories.push_subscriptions.clone())?,
            access_graph,
            access_comparison,
            digest_interval: Duration::from_std(settings.digest.interval)?,
        };
        let tokens = Arc::new(CompositeTokenVerifier {
            keys: repositories.api_keys.clone(),
            inner: identity.tokens,
            clock,
        });
        let chosen = Chosen {
            storage: database.as_ref().map_or(IN_MEMORY, |_| "postgres"),
            secrets: secrets_name,
            blobs: blobs_name,
            queue: queue_name,
            bus: bus_name,
            llm: llm_name,
            rag: rag_name,
        };
        tracing::info!(?chosen, "adapters");
        Ok(Self {
            cases: Arc::new(UseCases::new(&repositories, &services)),
            repositories,
            services,
            tokens,
            service_tokens: identity.service_tokens,
            authorization: identity.authorization,
            auth_gateway: identity.auth_gateway,
            chosen,
            database,
        })
    }

    pub async fn close(&self) {
        if let Some(database) = &self.database {
            database.close().await;
        }
    }
}

pub(crate) fn failure(error: AppError) -> anyhow::Error {
    match error {
        AppError::Domain(error) => anyhow!(error.to_string()),
        AppError::Internal(error) => error,
    }
}

fn or_build<T: ?Sized>(
    injected: Option<Arc<T>>,
    build: impl FnOnce() -> Result<Option<Arc<T>>>,
) -> Result<Option<Arc<T>>> {
    injected.map_or_else(build, |adapter| Ok(Some(adapter)))
}

struct Identity {
    tokens: Arc<dyn TokenVerifier>,
    service_tokens: Option<Arc<dyn ServiceTokens>>,
    authorization: Option<Arc<dyn Authorization>>,
    auth_gateway: Option<Arc<dyn AuthGateway>>,
    directory: Option<Arc<dyn Directory>>,
}

fn identity(
    settings: &Settings,
    http: &Http,
    overrides: &Overrides,
    clock: Arc<dyn Clock>,
) -> Result<Identity> {
    let config = &settings.auth;
    let is_configured = !config.base_url.is_empty();
    let auth_gateway: Option<Arc<dyn AuthGateway>> = if is_configured {
        let gateway = CyberdyneGateway::new(config, http.clone());
        Some(Arc::new(gateway.map_err(failure)?))
    } else {
        None
    };
    if let Some(tokens) = overrides.tokens.clone() {
        let sample = || Arc::new(memory::MemoryDirectory::default()) as Arc<dyn Directory>;
        let is_sample = settings.backend == Backend::Memory;
        let directory = overrides.directory.clone();
        return Ok(Identity {
            tokens,
            service_tokens: None,
            authorization: None,
            auth_gateway,
            directory: directory.or_else(|| is_sample.then(sample)),
        });
    }
    if !is_configured {
        bail!("auth_base_url is required unless a token verifier is injected");
    }
    let credentials = SharedCredentials::new(config, http.clone()).map_err(failure)?;
    let credentials: Arc<dyn ServiceTokens> = Arc::new(credentials);
    let tokens = JwksTokenVerifier::new(config, http.clone(), Some(credentials.clone()));
    let iam = IamAuthorization::new(config, http.clone(), credentials.clone());
    let directory = CyberdyneDirectory::new(config, http.clone(), credentials.clone(), clock);
    let directory: Arc<dyn Directory> = Arc::new(directory.map_err(failure)?);
    Ok(Identity {
        tokens: Arc::new(tokens.map_err(failure)?),
        service_tokens: Some(credentials),
        authorization: Some(Arc::new(iam.map_err(failure)?)),
        auth_gateway,
        directory: overrides.directory.clone().or(Some(directory)),
    })
}

fn secret_box(settings: &Settings) -> Result<Named<dyn SecretBox>> {
    let key = &settings.connector_secret_key;
    if !key.is_empty() {
        let secrets = FernetSecretBox::new(key).map_err(failure)?;
        return Ok((Arc::new(secrets), "fernet"));
    }
    // Credentials of real users must never be stored in the clear.
    if settings.backend == Backend::Postgres {
        bail!(
            "connector_secret_key is required for the postgres backend \
             (refusing to store secrets without real encryption)"
        );
    }
    Ok((Arc::new(memory::NaiveSecretBox), "unencrypted"))
}

fn rag(
    settings: &Settings,
    http: &Http,
    service_tokens: Option<Arc<dyn ServiceTokens>>,
) -> Result<Named<dyn Rag>> {
    if settings.rag_base_url.is_empty() {
        return Ok((Arc::new(memory::MemoryRag::default()), IN_MEMORY));
    }
    let own: Option<Arc<dyn ServiceTokens>> = match settings.rag_api_token.as_str() {
        "" => None,
        token => Some(Arc::new(StaticToken(token.to_owned()))),
    };
    let tokens = own
        .or(service_tokens)
        .ok_or_else(|| anyhow!("RAG needs rag_api_token or CyberdyneAuth credentials"))?;
    let rag = CyberdyneRag::new(&settings.rag_base_url, http.clone(), tokens);
    Ok((Arc::new(rag.map_err(failure)?), "cyberdyne"))
}

fn llm(settings: &Settings, http: &Http) -> Result<Named<dyn Llm>> {
    let config = settings.llm.clone();
    if config.api_key.is_empty() && config.base_url.is_empty() {
        return Ok((Arc::new(memory::ScriptedLlm::default()), "none"));
    }
    if settings.llm_provider == "anthropic" {
        let llm = Anthropic::new(config, http.clone()).map_err(failure)?;
        return Ok((Arc::new(llm), "anthropic"));
    }
    if settings.llm_provider == "openai" && config.base_url.is_empty() {
        let http = cyberarche_providers::client(RESPONSES_TIMEOUT).map_err(failure)?;
        let llm = OpenAiResponses::new(config, http).map_err(failure)?;
        return Ok((Arc::new(llm), "openai"));
    }
    let llm = OpenAiCompatible::new(config, http.clone()).map_err(failure)?;
    Ok((Arc::new(llm), "openai-compatible"))
}

fn blobs(settings: &Settings) -> Result<Named<dyn BlobStorage>> {
    if settings.blob_dir.is_empty() {
        return Ok((Arc::new(memory::MemoryBlobs::default()), IN_MEMORY));
    }
    let blobs = FileBlobs::new(&settings.blob_dir).map_err(failure)?;
    Ok((Arc::new(blobs), "files"))
}

fn redis(settings: &Settings) -> Result<Option<RedisClient>> {
    if settings.redis_url.is_empty() {
        return Ok(None);
    }
    RedisClient::new(&settings.redis_url)
        .map(Some)
        .map_err(failure)
}

fn queue(redis: Option<RedisClient>) -> Named<dyn TaskQueue> {
    match redis {
        Some(client) => (Arc::new(RedisTaskQueue::new(client)), "redis"),
        None => (Arc::new(memory::MemoryQueue::default()), IN_MEMORY),
    }
}

fn bus(redis: Option<RedisClient>) -> Named<dyn PeerBus> {
    match redis {
        Some(client) => (Arc::new(RedisBus(client)), "redis"),
        None => (Arc::new(memory::MemoryBus::default()), IN_MEMORY),
    }
}

fn images(settings: &Settings) -> Result<Option<Arc<dyn ImageGeneration>>> {
    if settings.image_api_key.is_empty() {
        return Ok(None);
    }
    let images = OpenAiImages::new(
        &settings.image_base_url,
        &settings.image_api_key,
        &settings.image_model,
        IMAGE_TIMEOUT,
    );
    Ok(Some(Arc::new(images.map_err(failure)?)))
}

fn interpreter(
    settings: &Settings,
    http: &Http,
    service_tokens: Option<Arc<dyn ServiceTokens>>,
) -> Result<Option<Arc<dyn CodeExecution>>> {
    let url = &settings.interpreter_url;
    let Some(tokens) = service_tokens.filter(|_| !url.is_empty()) else {
        return Ok(None);
    };
    let interpreter = CyberdyneInterpreter::new(url, http.clone(), tokens);
    Ok(Some(Arc::new(interpreter.map_err(failure)?)))
}

fn meetings(settings: &Settings, http: &Http) -> Result<Option<Arc<dyn Meetings>>> {
    if settings.meetings_url.is_empty() {
        return Ok(None);
    }
    let meetings = Cyberflies::new(&settings.meetings_url, http.clone());
    Ok(Some(Arc::new(meetings.map_err(failure)?)))
}

fn web_media(settings: &Settings, http: &Http) -> Result<Option<Arc<dyn WebMedia>>> {
    if settings.dao_url.is_empty() {
        return Ok(None);
    }
    let web = DaoBackend::new(&settings.dao_url, http.clone());
    Ok(Some(Arc::new(web.map_err(failure)?)))
}

fn google(settings: &Settings, http: &Http) -> Result<Option<Arc<dyn GoogleWorkspace>>> {
    let config = &settings.google;
    if config.client_id.is_empty() || config.client_secret.is_empty() {
        return Ok(None);
    }
    let google = GoogleClient::new(config.clone(), &GoogleHosts::default(), http);
    Ok(Some(Arc::new(google.map_err(failure)?)))
}

fn channels(
    settings: &Settings,
    http: &Http,
    subscriptions: Arc<dyn PushSubscriptionRepository>,
) -> Result<Vec<Arc<dyn NotificationChannel>>> {
    let mut channels: Vec<Arc<dyn NotificationChannel>> = Vec::new();
    if !settings.notification_webhook_url.is_empty() {
        channels.push(Arc::new(Webhook {
            url: settings.notification_webhook_url.clone(),
            http: http.clone(),
        }));
    }
    if !settings.push_vapid_private_key.is_empty() {
        let subject = match settings.push_vapid_subject.as_str() {
            "" => DEFAULT_PUSH_SUBJECT,
            subject => subject,
        };
        channels.push(Arc::new(WebPush {
            subscriptions,
            key: VapidKey::new(&settings.push_vapid_private_key).map_err(failure)?,
            subject: subject.to_owned(),
            http: http.clone(),
        }));
    }
    Ok(channels)
}

async fn repositories(
    settings: &Settings,
    clock: Arc<dyn Clock>,
) -> Result<(Repositories, Option<Database>)> {
    if settings.backend == Backend::Memory {
        return Ok((Repositories::in_memory(clock), None));
    }
    let database = Database::connect(&settings.database_url).await;
    let database = database.map_err(failure)?;
    Ok((in_postgres(&database), Some(database)))
}

pub(crate) fn in_postgres(database: &Database) -> Repositories {
    let db = || database.clone();
    Repositories {
        workspaces: Arc::new(postgres::PostgresWorkspaces(db())),
        documents: Arc::new(postgres::PostgresDocuments(db())),
        snapshots: Arc::new(postgres::PostgresSnapshots(db())),
        memberships: Arc::new(postgres::PostgresMemberships(db())),
        update_log: Arc::new(postgres::PostgresUpdateLog(db())),
        ingestions: Arc::new(postgres::PostgresIngestions(db())),
        agent_runs: Arc::new(postgres::PostgresAgentRuns(db())),
        connectors: Arc::new(postgres::PostgresConnectors(db())),
        share_links: Arc::new(postgres::PostgresShareLinks(db())),
        comments: Arc::new(postgres::PostgresComments(db())),
        annotations: Arc::new(postgres::PostgresAnnotations(db())),
        api_keys: Arc::new(postgres::PostgresApiKeys(db())),
        teamspaces: Arc::new(postgres::PostgresTeamspaces(db())),
        favorites: Arc::new(postgres::PostgresFavorites(db())),
        collections: Arc::new(postgres::PostgresCollections(db())),
        reminders: Arc::new(postgres::PostgresReminderState(db())),
        folders: Arc::new(postgres::PostgresFolders(db())),
        inferred_links: Arc::new(postgres::PostgresInferredLinks(db())),
        notifications: Arc::new(postgres::PostgresNotifications(db())),
        notification_prefs: Arc::new(postgres::PostgresNotificationPreferences(db())),
        push_subscriptions: Arc::new(postgres::PostgresPushSubscriptions(db())),
        templates: Arc::new(postgres::PostgresTemplates(db())),
        custom_instructions: Arc::new(postgres::PostgresCustomInstructions(db())),
        agent_memories: Arc::new(postgres::PostgresAgentMemories(db())),
        agent_skills: Arc::new(postgres::PostgresAgentSkills(db())),
        scheduled_agents: Arc::new(postgres::PostgresScheduledAgents(db())),
        google_connections: Arc::new(postgres::PostgresGoogleConnections(db())),
        access_changes: Arc::new(postgres::PostgresAccessChanges(db())),
    }
}
