//! What a deployment can configure: `CYBERARCHE_*` variables, the same for
//! every role.

use crate::environment::Environment;
use anyhow::{Result, bail};
use cyberarche_providers::{AuthConfig, GoogleConfig, LlmConfig};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backend {
    Postgres,
    /// Forgets everything when the process ends. For tests and samples.
    #[default]
    Memory,
}

/// Who decides about access. The relationship graph cannot do it yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessDecisions {
    #[default]
    Local,
    /// The local rules, and what the graph would decide is compared with it.
    Compare,
}

impl AccessDecisions {
    fn read(text: &str) -> Result<Self> {
        match text.trim() {
            "" | "local" => Ok(Self::Local),
            "compare" => Ok(Self::Compare),
            "pyloros" => bail!(
                "CYBERARCHE_ACCESS_DECISIONS=pyloros is not possible yet, use local or compare"
            ),
            other => {
                bail!("CYBERARCHE_ACCESS_DECISIONS must be local or compare, not {other:?}")
            }
        }
    }
}

/// A job that runs again and again in the API process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub enabled: bool,
    pub interval: Duration,
}

#[derive(Clone)]
pub struct Settings {
    pub backend: Backend,
    pub database_url: String,

    /// An empty `base_url` leaves out CyberdyneAuth.
    pub auth: AuthConfig,

    pub rag_base_url: String,
    pub rag_api_token: String,
    pub rag_webhook_secret: String,

    /// `anthropic`, or anything else for an OpenAI-compatible API.
    pub llm_provider: String,
    pub llm: LlmConfig,

    pub image_api_key: String,
    pub image_model: String,
    pub image_base_url: String,

    pub interpreter_url: String,
    pub meetings_url: String,
    pub dao_url: String,

    pub notification_webhook_url: String,
    pub push_vapid_public_key: String,
    pub push_vapid_private_key: String,
    pub push_vapid_subject: String,

    pub google: GoogleConfig,

    pub connector_secret_key: String,

    /// Empty for a single process that shares nothing.
    pub redis_url: String,
    pub blob_dir: String,

    pub cors_origins: Vec<String>,

    pub scheduled_agents: Schedule,
    pub digest: Schedule,
    pub reminders: Schedule,

    /// Whether the workers keep the relationships in Pyloros in step with the rows.
    pub access_sync: bool,
    pub access_decisions: AccessDecisions,
    /// How many of 100 checks are compared, besides all of requests for changes.
    pub access_compare_percent: u8,

    pub api_host: String,
    pub api_port: u16,
    pub mcp_host: String,
    pub mcp_port: u16,
    pub mcp_allowed_hosts: String,
}

impl Settings {
    pub fn load() -> Result<Self> {
        Self::read(&Environment::load()?)
    }

    pub fn read(variables: &Environment) -> Result<Self> {
        let text = |name: &str, default: &str| variables.text(&prefixed(name), default);
        let secret = |name: &str| text(name, "");
        let port = |name: &str, default: u16| variables.number(&prefixed(name), default);
        let schedule = |flag: &str, interval: &str, seconds: u64| -> Result<Schedule> {
            Ok(Schedule {
                enabled: variables.flag(&prefixed(flag), true)?,
                interval: Duration::from_secs(variables.number(&prefixed(interval), seconds)?),
            })
        };
        let backend = match text("backend", "memory").as_str() {
            "postgres" => Backend::Postgres,
            _ => Backend::Memory,
        };
        let auth_base_url = text(
            "auth_base_url",
            "https://auth.backend.coolify.cyberdynecorp.ai",
        );
        let access_compare_percent = variables.number(&prefixed("access_compare_percent"), 10)?;
        if access_compare_percent > 100 {
            bail!("CYBERARCHE_ACCESS_COMPARE_PERCENT must be at most 100");
        }
        // CyberdyneAuth issues tokens in the name of its own URL.
        let issuer = Some(auth_base_url.trim_end_matches('/').to_owned());
        let configured_issuer = variables.optional(&prefixed("auth_issuer"));
        Ok(Self {
            backend,
            database_url: secret("database_url"),
            auth: AuthConfig {
                client_id: secret("auth_client_id"),
                client_secret: secret("auth_client_secret"),
                audience: variables.optional(&prefixed("auth_audience")),
                issuer: configured_issuer.or(issuer).filter(|text| !text.is_empty()),
                tenant_claim: text("auth_tenant_claim", "org_id"),
                base_url: auth_base_url,
            },
            rag_base_url: text("rag_base_url", "https://cyberrag.coolify.cyberdynecorp.ai"),
            rag_api_token: secret("rag_api_token"),
            rag_webhook_secret: secret("rag_webhook_secret"),
            llm_provider: text("llm_provider", "anthropic"),
            llm: LlmConfig {
                model: text("llm_model", "claude-sonnet-5"),
                api_key: secret("llm_api_key"),
                base_url: secret("llm_base_url"),
                ..LlmConfig::default()
            },
            image_api_key: secret("image_api_key"),
            image_model: text("image_model", "gpt-image-1"),
            image_base_url: secret("image_base_url"),
            interpreter_url: text(
                "interpreter_url",
                "https://interpreter.backend.coolify.cyberdynecorp.ai",
            ),
            meetings_url: text(
                "meetings_url",
                "https://cyberflies.backend.coolify.cyberdynecorp.ai",
            ),
            dao_url: text("dao_url", "https://dao.backend.coolify.cyberdynecorp.ai"),
            notification_webhook_url: secret("notification_webhook_url"),
            push_vapid_public_key: secret("push_vapid_public_key"),
            push_vapid_private_key: secret("push_vapid_private_key"),
            push_vapid_subject: secret("push_vapid_subject"),
            google: GoogleConfig {
                client_id: secret("google_client_id"),
                client_secret: secret("google_client_secret"),
                redirect_uri: secret("google_redirect_uri"),
            },
            connector_secret_key: secret("connector_secret_key"),
            redis_url: secret("redis_url"),
            blob_dir: secret("blob_dir"),
            cors_origins: variables.list(&prefixed("cors_origins"), &["http://localhost:5173"])?,
            scheduled_agents: schedule("enable_scheduler", "scheduler_interval_seconds", 60)?,
            digest: schedule("enable_digest", "digest_interval_seconds", 86_400)?,
            reminders: schedule("enable_reminders", "reminder_interval_seconds", 300)?,
            access_sync: variables.flag(&prefixed("access_sync_enabled"), false)?,
            access_decisions: AccessDecisions::read(&text("access_decisions", "local"))?,
            access_compare_percent,
            api_host: text("api_host", "0.0.0.0"),
            api_port: port("api_port", 8000)?,
            mcp_host: text("mcp_host", "0.0.0.0"),
            mcp_port: port("mcp_port", 8100)?,
            mcp_allowed_hosts: secret("mcp_allowed_hosts"),
        })
    }
}

fn prefixed(name: &str) -> String {
    format!("CYBERARCHE_{}", name.to_uppercase())
}
