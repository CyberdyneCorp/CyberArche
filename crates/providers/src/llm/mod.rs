//! Chat providers, all with the same normalized tool calls (ai-agent spec).

mod anthropic;
mod openai;

use anyhow::Context;
use serde_json::{Map, Value};

pub use anthropic::Anthropic;
pub use openai::OpenAiCompatible;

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
