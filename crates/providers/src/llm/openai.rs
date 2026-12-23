use super::{LlmConfig, read_arguments};
use crate::http::{Api, send_json};
use crate::json::{filled_text, objects, text};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::{Llm, LlmMessage, LlmResponse, ToolCall, ToolSpec};
use reqwest::Client;
use serde_json::{Map, Value, json};

const DEFAULT_BASE: &str = "https://api.openai.com/v1";

/// OpenAI's chat API, also offered by local runtimes such as Ollama, vLLM and
/// llama.cpp.
pub struct OpenAiCompatible {
    api: Api,
    config: LlmConfig,
}

impl OpenAiCompatible {
    pub fn new(config: LlmConfig, http: Client) -> AppResult<Self> {
        let api = Api::new(http, config.base_url_or(DEFAULT_BASE))?;
        Ok(Self { api, config })
    }
}

#[async_trait]
impl Llm for OpenAiCompatible {
    async fn complete(
        &self,
        messages: &[LlmMessage],
        tools: &[ToolSpec],
        reasoning_effort: Option<&str>,
    ) -> AppResult<LlmResponse> {
        // Reasoning models refuse the older `max_tokens`; the others accept both.
        let mut body = json!({
            "model": self.config.model,
            "max_completion_tokens": self.config.max_tokens,
            "messages": messages.iter().map(write_message).collect::<Vec<_>>(),
        });
        let effort = reasoning_effort.filter(|effort| !effort.is_empty());
        if let Some(effort) = effort.filter(|_| is_reasoning_model(&self.config.model)) {
            body["reasoning_effort"] = json!(effort);
        }
        if !tools.is_empty() {
            body["tools"] = tools.iter().map(write_tool).collect();
        }
        let mut request = self.api.http.post(self.api.url("chat/completions", &[]));
        if !self.config.api_key.is_empty() {
            request = request.bearer_auth(&self.config.api_key);
        }
        Ok(read_response(&send_json(request.json(&body)).await?)?)
    }
}

/// GPT-5 and the o-series (o1, o3, o4 and so on). Other models refuse requests
/// with a `reasoning_effort`.
fn is_reasoning_model(model: &str) -> bool {
    let model = model.to_lowercase();
    let family = model.split('-').next().unwrap_or_default();
    let is_o_series = matches!(family.as_bytes(), [b'o', b'1' | b'3'..=b'9']);
    is_o_series || model.starts_with("gpt-5")
}

fn write_message(message: &LlmMessage) -> Value {
    match message {
        LlmMessage::System(content) => json!({"role": "system", "content": content}),
        LlmMessage::User(content) => json!({"role": "user", "content": content}),
        LlmMessage::Assistant {
            content,
            tool_calls,
        } if tool_calls.is_empty() => json!({"role": "assistant", "content": content}),
        LlmMessage::Assistant {
            content,
            tool_calls,
        } => json!({
            "role": "assistant",
            "content": Some(content).filter(|content| !content.is_empty()),
            "tool_calls": tool_calls.iter().map(write_call).collect::<Vec<_>>(),
        }),
        LlmMessage::ToolResult { call_id, content } => {
            json!({"role": "tool", "tool_call_id": call_id, "content": content})
        }
    }
}

fn write_call(call: &ToolCall) -> Value {
    let arguments = json_text(&call.arguments);
    let function = json!({"name": call.name, "arguments": arguments});
    json!({"id": call.id, "type": "function", "function": function})
}

fn json_text(arguments: &Map<String, Value>) -> String {
    json!(arguments).to_string()
}

fn write_tool(tool: &ToolSpec) -> Value {
    let function = json!({
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.parameters,
    });
    json!({"type": "function", "function": function})
}

fn read_response(answer: &Value) -> anyhow::Result<LlmResponse> {
    let message = answer.pointer("/choices/0/message");
    let message = message.context("the model returned no message")?;
    let calls = objects(message, "tool_calls").map(|call| {
        let function = &call["function"];
        Ok(ToolCall {
            id: filled_text(call, "id").context("tool call without id")?,
            name: filled_text(function, "name").context("tool call without name")?,
            arguments: read_arguments(&function["arguments"])?,
        })
    });
    Ok(LlmResponse {
        text: text(message, "content"),
        tool_calls: calls.collect::<anyhow::Result<_>>()?,
        model: text(answer, "model"),
    })
}
