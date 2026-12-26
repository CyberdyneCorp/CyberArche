use crate::error::{AppError, AppResult};
use crate::ports::llm::LlmMessage;

pub(super) const SYSTEM: &str = include_str!("system_prompt.txt");

pub(super) const CONTINUE: &str = "You are an inline writing assistant. Continue the user's text \
    naturally from exactly where it ends. Output ONLY the continuation text to append — no \
    preamble, no quotes, no markdown, no repetition of the given text. Keep it to one or two \
    sentences.";

/// A turn of the conversation, as sent by the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTurn {
    /// "assistant" or "agent" for replies; anything else is the user.
    pub role: String,
    pub content: String,
}

const HISTORY_CHARS: usize = 4000;

/// The last turns as messages, without blank ones and cut to a maximum length.
pub(in crate::use_cases) fn history_messages(
    history: &[ChatTurn],
    max_turns: usize,
) -> impl Iterator<Item = LlmMessage> {
    let recent = &history[history.len().saturating_sub(max_turns)..];
    recent.iter().filter_map(|turn| {
        let text = turn.content.trim();
        if text.is_empty() {
            return None;
        }
        let content = text.chars().take(HISTORY_CHARS).collect();
        Some(match turn.role.as_str() {
            "assistant" | "agent" => LlmMessage::Assistant {
                content,
                tool_calls: Vec::new(),
                original: Vec::new(),
            },
            _ => LlmMessage::User(content),
        })
    })
}

/// The system prompt to change a selected text.
pub(super) fn transform(action: &str, target: Option<&str>) -> AppResult<String> {
    let instruction = match action {
        "rewrite" => "Rewrite the text to be clearer and more polished, preserving meaning.",
        "shorten" => "Make the text more concise while preserving meaning.",
        "expand" => "Expand the text with more detail and explanation.",
        "fix" => "Fix spelling, grammar, and punctuation. Change nothing else.",
        "translate" => {
            let language = target.filter(|name| !name.is_empty()).unwrap_or("English");
            &format!("Translate the text into {language}. Output only the translation.")
        }
        _ => {
            let message = format!("unknown transform action: {action}");
            return Err(AppError::validation(&message));
        }
    };
    Ok(format!(
        "You transform a snippet of the user's text. Return ONLY the transformed text: no \
         preamble, no explanation, no surrounding quotes, and no markdown code fences. \
         {instruction}"
    ))
}

pub(super) fn summarize(blocks: &[String]) -> String {
    if blocks.is_empty() {
        return "Summarize this document concisely for a reader who has not seen it. Cite the \
                block ids you drew from."
            .to_owned();
    }
    format!(
        "Summarize only these blocks, ignoring the rest of the document: {}. Write for a reader \
         who has not seen them, and cite the block ids you drew from.",
        blocks.join(", ")
    )
}
