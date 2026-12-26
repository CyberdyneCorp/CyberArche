//! The loop of a run: the model asks for tools until it has an answer.

use super::{AgentUseCases, Session, ToolKind, classify_tool};
use crate::error::AppResult;
use crate::ports::agent::AgentRun;
use crate::ports::llm::{LlmMessage, LlmResponse, ToolCall};
use chrono::{DateTime, Duration, Utc};
use cyberarche_domain::ids::WorkspaceId;
use serde_json::{Map, Value};

const MAX_ROUNDS: usize = 8;
const LOGGED_RESULT_CHARS: usize = 4000;
const RECORDED_ANSWER_CHARS: usize = 500;

/// A tool call, for the chat to show.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallLog {
    pub name: String,
    pub kind: ToolKind,
    pub arguments: Map<String, Value>,
    pub result: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Succeeded,
    StoppedRounds,
    StoppedActions,
    StoppedTimeout,
}

impl RunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::StoppedRounds => "stopped_rounds",
            Self::StoppedActions => "stopped_actions",
            Self::StoppedTimeout => "stopped_timeout",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundLimits {
    pub tool_rounds: usize,
    pub actions: Option<usize>,
    pub wall_seconds: Option<i64>,
}

impl Default for BackgroundLimits {
    fn default() -> Self {
        Self {
            tool_rounds: MAX_ROUNDS,
            actions: None,
            wall_seconds: None,
        }
    }
}

impl BackgroundLimits {
    pub(super) fn starting_at(self, now: DateTime<Utc>) -> RunLimits {
        RunLimits {
            rounds: self.tool_rounds,
            actions: self.actions,
            deadline: self
                .wall_seconds
                .map(|limit| now + Duration::seconds(limit)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundResult {
    pub text: String,
    pub outcome: RunOutcome,
    pub edited: bool,
    pub tools_used: Vec<String>,
    pub workspace_id: WorkspaceId,
}

pub(super) struct RunLimits {
    rounds: usize,
    actions: Option<usize>,
    deadline: Option<DateTime<Utc>>,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            rounds: MAX_ROUNDS,
            actions: None,
            deadline: None,
        }
    }
}

impl RunLimits {
    fn actions_reached(&self, done: usize) -> bool {
        self.actions.is_some_and(|limit| done >= limit)
    }

    /// Why no further round may start.
    fn stop(&self, now: DateTime<Utc>, actions: usize) -> Option<RunOutcome> {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            return Some(RunOutcome::StoppedTimeout);
        }
        self.actions_reached(actions)
            .then_some(RunOutcome::StoppedActions)
    }
}

pub(super) struct FinishedRun {
    pub(super) text: String,
    pub(super) outcome: RunOutcome,
    pub(super) tool_calls: Vec<ToolCallLog>,
}

impl FinishedRun {
    /// Whether the agent used a tool that changes the document.
    pub(super) fn edited(&self) -> bool {
        let edits = |call: &ToolCallLog| call.kind == ToolKind::Editing;
        self.tool_calls.iter().any(edits)
    }
}

fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

impl AgentUseCases {
    /// Runs to an answer or a limit, and records the run.
    pub(super) async fn run(
        &self,
        session: &Session<'_>,
        prompt: &str,
        mut messages: Vec<LlmMessage>,
        effort: &str,
        limits: &RunLimits,
    ) -> AppResult<FinishedRun> {
        let mut log = Vec::new();
        let (response, outcome) = self
            .run_rounds(session, &mut messages, effort, limits, &mut log)
            .await?;
        let mut record = AgentRun {
            prompt: prompt.to_owned(),
            tools_used: log.iter().map(|call| call.name.clone()).collect(),
            outcome: Some(cut(&response.text, RECORDED_ANSWER_CHARS)),
            ..self.new_run(session.caller, session.document)
        };
        if !response.model.is_empty() {
            record.model = response.model;
        }
        self.runs.add(&record).await?;
        Ok(FinishedRun {
            text: response.text,
            outcome,
            tool_calls: log,
        })
    }

    async fn run_rounds(
        &self,
        session: &Session<'_>,
        messages: &mut Vec<LlmMessage>,
        effort: &str,
        limits: &RunLimits,
        log: &mut Vec<ToolCallLog>,
    ) -> AppResult<(LlmResponse, RunOutcome)> {
        let tools = self.available_tools(session).await?;
        let mut response = self.llm.complete(messages, &tools, Some(effort)).await?;
        for _ in 0..limits.rounds.max(1) {
            if response.tool_calls.is_empty() {
                return Ok((response, RunOutcome::Succeeded));
            }
            if let Some(stop) = limits.stop(self.clock.now(), log.len()) {
                return Ok((response, stop));
            }
            messages.push(LlmMessage::Assistant {
                content: response.text.clone(),
                tool_calls: response.tool_calls.clone(),
                original: response.original.clone(),
            });
            for call in &response.tool_calls {
                if limits.actions_reached(log.len()) {
                    return Ok((response, RunOutcome::StoppedActions));
                }
                messages.push(self.answer_call(session, call, log).await);
            }
            response = self.llm.complete(messages, &tools, Some(effort)).await?;
        }
        let outcome = if response.tool_calls.is_empty() {
            RunOutcome::Succeeded
        } else {
            RunOutcome::StoppedRounds
        };
        Ok((response, outcome))
    }

    /// Runs one tool call, logs it, and returns the message with its result.
    async fn answer_call(
        &self,
        session: &Session<'_>,
        call: &ToolCall,
        log: &mut Vec<ToolCallLog>,
    ) -> LlmMessage {
        let result = self.run_tool(session, call).await;
        log.push(ToolCallLog {
            name: call.name.clone(),
            kind: classify_tool(&call.name),
            arguments: call.arguments.clone(),
            result: cut(&result, LOGGED_RESULT_CHARS),
            ok: !result.starts_with("error:"),
        });
        LlmMessage::ToolResult {
            call_id: call.id.clone(),
            content: result,
        }
    }
}
