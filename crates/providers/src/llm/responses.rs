use super::{LlmConfig, is_reasoning_model, read_arguments};
use crate::http::{Api, send_json};
use crate::json::{filled_text, objects, text};
use anyhow::{Context, bail};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::{Llm, LlmMessage, LlmResponse, ToolCall, ToolSpec};
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

const DEFAULT_BASE: &str = "https://api.openai.com/v1";
/// Reasoning counts towards the limit. OpenAI advises to leave this much room.
const MAX_OUTPUT_TOKENS: u32 = 25_000;
/// Nothing is sent while the model reasons.
pub const RESPONSES_TIMEOUT: Duration = Duration::from_secs(120);

/// OpenAI's Responses API. From GPT-6 on, models that reason call tools only here.
pub struct OpenAiResponses {
    api: Api,
    config: LlmConfig,
}

impl OpenAiResponses {
    pub fn new(config: LlmConfig, http: Client) -> AppResult<Self> {
        let api = Api::new(http, config.base_url_or(DEFAULT_BASE))?;
        Ok(Self { api, config })
    }
}

#[async_trait]
impl Llm for OpenAiResponses {
    async fn complete(
        &self,
        messages: &[LlmMessage],
        tools: &[ToolSpec],
        reasoning_effort: Option<&str>,
    ) -> AppResult<LlmResponse> {
        let mut body = json!({
            "model": self.config.model,
            "max_output_tokens": MAX_OUTPUT_TOKENS,
            "store": false,
            "input": messages.iter().flat_map(write_message).collect::<Vec<_>>(),
        });
        let effort = reasoning_effort.filter(|effort| !effort.is_empty());
        if let Some(effort) = effort.filter(|_| is_reasoning_model(&self.config.model)) {
            body["reasoning"] = json!({"effort": effort});
        }
        if !tools.is_empty() {
            body["tools"] = tools.iter().map(write_tool).collect();
        }
        let request = self.api.http.post(self.api.url("responses", &[]));
        let request = request.bearer_auth(&self.config.api_key).json(&body);
        Ok(read_response(&send_json(request).await?)?)
    }
}

fn write_message(message: &LlmMessage) -> Vec<Value> {
    match message {
        LlmMessage::System(content) => vec![json!({"role": "system", "content": content})],
        LlmMessage::User(content) => vec![json!({"role": "user", "content": content})],
        LlmMessage::Assistant { original, .. } if !original.is_empty() => original.clone(),
        LlmMessage::Assistant {
            content,
            tool_calls,
            ..
        } => {
            let said = json!({"role": "assistant", "content": content});
            let said = (!content.is_empty()).then_some(said);
            let calls = tool_calls.iter().map(write_call);
            said.into_iter().chain(calls).collect()
        }
        LlmMessage::ToolResult { call_id, content } => vec![json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": content,
        })],
    }
}

fn write_call(call: &ToolCall) -> Value {
    json!({
        "type": "function_call",
        "call_id": call.id,
        "name": call.name,
        "arguments": json!(call.arguments).to_string(),
    })
}

fn write_tool(tool: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.parameters,
        // Strict tools have no optional arguments.
        "strict": false,
    })
}

fn read_response(answer: &Value) -> anyhow::Result<LlmResponse> {
    if answer["status"] == "failed" {
        let reason = filled_text(&answer["error"], "message");
        bail!("the model failed: {}", reason.unwrap_or_default());
    }
    let calls = objects(answer, "output").filter(|item| item["type"] == "function_call");
    let response = LlmResponse {
        text: read_text(answer),
        tool_calls: calls.map(read_call).collect::<anyhow::Result<_>>()?,
        model: text(answer, "model"),
        original: objects(answer, "output").cloned().collect(),
    };
    let is_empty = response.text.is_empty() && response.tool_calls.is_empty();
    if is_empty && answer["status"] == "incomplete" {
        let reason = text(&answer["incomplete_details"], "reason");
        bail!("the model stopped before it answered: {reason}");
    }
    Ok(response)
}

/// What the model said, or why it refuses to answer.
fn read_text(answer: &Value) -> String {
    let messages = objects(answer, "output").filter(|item| item["type"] == "message");
    let parts = messages.flat_map(|message| objects(message, "content"));
    let texts = parts.filter_map(|part| match part["type"].as_str() {
        Some("output_text") => Some(text(part, "text")),
        Some("refusal") => Some(text(part, "refusal")),
        _ => None,
    });
    texts.collect()
}

fn read_call(call: &Value) -> anyhow::Result<ToolCall> {
    Ok(ToolCall {
        id: filled_text(call, "call_id").context("tool call without id")?,
        name: filled_text(call, "name").context("tool call without name")?,
        arguments: read_arguments(&call["arguments"])?,
    })
}
