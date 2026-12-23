use crate::error::AppResult;
use crate::ports::llm::{Llm, LlmMessage, LlmResponse, ToolSpec};
use async_trait::async_trait;
use parking_lot::Mutex;
use std::collections::VecDeque;

/// Replays prepared responses and records what it was asked.
#[derive(Debug, Default)]
pub struct ScriptedLlm {
    responses: Mutex<VecDeque<LlmResponse>>,
    requests: Mutex<Vec<LlmRequest>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LlmRequest {
    pub messages: Vec<LlmMessage>,
    pub tools: Vec<ToolSpec>,
    pub reasoning_effort: Option<String>,
}

impl ScriptedLlm {
    /// Replaces the responses still to come.
    pub fn script(&self, responses: impl IntoIterator<Item = LlmResponse>) {
        *self.responses.lock() = responses.into_iter().collect();
    }

    pub fn requests(&self) -> Vec<LlmRequest> {
        self.requests.lock().clone()
    }
}

#[async_trait]
impl Llm for ScriptedLlm {
    async fn complete(
        &self,
        messages: &[LlmMessage],
        tools: &[ToolSpec],
        reasoning_effort: Option<&str>,
    ) -> AppResult<LlmResponse> {
        self.requests.lock().push(LlmRequest {
            messages: messages.to_vec(),
            tools: tools.to_vec(),
            reasoning_effort: reasoning_effort.map(str::to_owned),
        });
        let exhausted = || LlmResponse {
            text: "(exhausted)".to_owned(),
            ..LlmResponse::default()
        };
        Ok(self.responses.lock().pop_front().unwrap_or_else(exhausted))
    }
}
