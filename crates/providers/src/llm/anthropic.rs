use super::{LlmConfig, read_arguments};
use crate::http::{Api, send_json};
use crate::json::{filled_text, objects, text};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::{Llm, LlmMessage, LlmResponse, ToolCall, ToolSpec};
use reqwest::Client;
use serde_json::{Value, json};

const DEFAULT_BASE: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2023-06-01";

/// The Anthropic Messages API.
pub struct Anthropic {
    api: Api,
    config: LlmConfig,
}

impl Anthropic {
    pub fn new(config: LlmConfig, http: Client) -> AppResult<Self> {
        let api = Api::new(http, config.base_url_or(DEFAULT_BASE))?;
        Ok(Self { api, config })
    }
}

#[async_trait]
impl Llm for Anthropic {
    async fn complete(
        &self,
        messages: &[LlmMessage],
        tools: &[ToolSpec],
        _reasoning_effort: Option<&str>,
    ) -> AppResult<LlmResponse> {
        let mut body = json!({
            "model": self.config.model,
            "max_tokens": self.config.max_tokens,
            "messages": messages.iter().filter_map(write_message).collect::<Vec<_>>(),
        });
        if let Some(system) = system_prompt(messages) {
            body["system"] = json!(system);
        }
        if !tools.is_empty() {
            body["tools"] = tools.iter().map(write_tool).collect();
        }
        let request = self.api.http.post(self.api.url("v1/messages", &[]));
        let request = request
            .header("x-api-key", &self.config.api_key)
            .header("anthropic-version", API_VERSION)
            .json(&body);
        Ok(read_response(&send_json(request).await?)?)
    }
}

/// The system prompt is not a message in this API. The last one counts.
fn system_prompt(messages: &[LlmMessage]) -> Option<&str> {
    let prompt = messages.iter().rev().find_map(|message| match message {
        LlmMessage::System(prompt) => Some(prompt.as_str()),
        _ => None,
    });
    prompt.filter(|prompt| !prompt.is_empty())
}

fn write_message(message: &LlmMessage) -> Option<Value> {
    Some(match message {
        LlmMessage::System(_) => return None,
        LlmMessage::User(content) => json!({"role": "user", "content": content}),
        LlmMessage::Assistant {
            content,
            tool_calls,
            ..
        } if tool_calls.is_empty() => json!({"role": "assistant", "content": content}),
        LlmMessage::Assistant {
            content,
            tool_calls,
            ..
        } => {
            let said = (!content.is_empty()).then(|| json!({"type": "text", "text": content}));
            let blocks = said.into_iter().chain(tool_calls.iter().map(write_call));
            json!({"role": "assistant", "content": blocks.collect::<Vec<_>>()})
        }
        LlmMessage::ToolResult { call_id, content } => json!({
            "role": "user",
            "content": [{"type": "tool_result", "tool_use_id": call_id, "content": content}],
        }),
    })
}

fn write_call(call: &ToolCall) -> Value {
    json!({"type": "tool_use", "id": call.id, "name": call.name, "input": call.arguments})
}

fn write_tool(tool: &ToolSpec) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "input_schema": tool.parameters,
    })
}

fn read_response(answer: &Value) -> anyhow::Result<LlmResponse> {
    let blocks = |kind| {
        let blocks = objects(answer, "content");
        blocks.filter(move |block| block["type"] == kind)
    };
    let texts: Vec<_> = blocks("text").map(|block| text(block, "text")).collect();
    let calls = blocks("tool_use").map(|block| {
        Ok(ToolCall {
            id: filled_text(block, "id").context("tool call without id")?,
            name: filled_text(block, "name").context("tool call without name")?,
            arguments: read_arguments(&block["input"])?,
        })
    });
    Ok(LlmResponse {
        text: texts.join("\n"),
        tool_calls: calls.collect::<anyhow::Result<_>>()?,
        model: text(answer, "model"),
        original: Vec::new(),
    })
}
