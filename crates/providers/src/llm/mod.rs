//! Chat providers, all with the same normalized tool calls (ai-agent spec).

mod anthropic;
mod openai;
mod responses;

use anyhow::Context;
use serde_json::{Map, Value};

pub use anthropic::Anthropic;
pub use openai::OpenAiCompatible;
pub use responses::{OpenAiResponses, RESPONSES_TIMEOUT};

#[derive(Clone)]
pub struct LlmConfig {
    pub model: String,
    pub api_key: String,
    /// Empty for the provider's own API.
    pub base_url: String,
    pub max_tokens: u32,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            model: "claude-sonnet-5".to_owned(),
            api_key: String::new(),
            base_url: String::new(),
            max_tokens: 4096,
        }
    }
}

impl LlmConfig {
    fn base_url_or<'a>(&'a self, default: &'a str) -> &'a str {
        if self.base_url.is_empty() {
            default
        } else {
            &self.base_url
        }
    }
}

/// The o-series (o1, o3, o4 and so on), and GPT-5 and later. Other models refuse
/// requests with a reasoning effort.
fn is_reasoning_model(model: &str) -> bool {
    let model = model.to_lowercase();
    let family = model.split('-').next().unwrap_or_default();
    let is_o_series = matches!(family.as_bytes(), [b'o', b'1' | b'3'..=b'9']);
    is_o_series || gpt_generation(&model).is_some_and(|generation| generation >= 5)
}

/// 6 for "gpt-6-luna" and "gpt-6.1-terra".
fn gpt_generation(model: &str) -> Option<u32> {
    let version = model.strip_prefix("gpt-")?;
    let digits = version.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// Arguments of a tool call, given as an object or as its JSON text.
fn read_arguments(arguments: &Value) -> anyhow::Result<Map<String, Value>> {
    match arguments {
        Value::Null => Ok(Map::new()),
        Value::String(text) if text.is_empty() => Ok(Map::new()),
        Value::String(text) => serde_json::from_str(text).context("unreadable tool arguments"),
        Value::Object(arguments) => Ok(arguments.clone()),
        _ => anyhow::bail!("tool arguments are not an object"),
    }
}
