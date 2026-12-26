//! Chat with tool calls, independent of the provider (ai-agent spec).

use crate::error::AppResult;
use async_trait::async_trait;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema.
    pub parameters: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LlmMessage {
    System(String),
    User(String),
    Assistant {
        content: String,
        tool_calls: Vec<ToolCall>,
        /// From the [`LlmResponse`]. Empty for an answer from an earlier request.
        original: Vec<Value>,
    },
    ToolResult {
        call_id: String,
        content: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LlmResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub model: String,
    /// The answer in the provider's own form, such as its reasoning. The provider
    /// needs it back together with the results of the tool calls.
    pub original: Vec<Value>,
}

#[async_trait]
pub trait Llm: Send + Sync {
    /// `reasoning_effort` ("low", "medium" or "high") is a hint for
    /// models that support it.
    async fn complete(
        &self,
        messages: &[LlmMessage],
        tools: &[ToolSpec],
        reasoning_effort: Option<&str>,
    ) -> AppResult<LlmResponse>;
}
