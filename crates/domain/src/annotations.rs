//! Highlights and notes on selected text (annotations spec).

use crate::error::{DomainError, DomainResult};
use crate::ids::{DocumentId, UserId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

pub const MAX_QUOTE_CHARS: usize = 1000;
/// How much text an anchor records on each side of the quote.
pub const CONTEXT_CHARS: usize = 32;
pub const MAX_NOTE_BYTES: usize = 8 * 1024;
pub const MAX_ANNOTATIONS_PER_DOCUMENT: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationColour {
    Yellow,
    Green,
    Blue,
    Pink,
}

impl AnnotationColour {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Pink => "pink",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Yellow, Self::Green, Self::Blue, Self::Pink]
            .into_iter()
            .find(|colour| colour.as_str() == text)
    }
}

/// Where the selected text was. Offsets count the Unicode code points of the
/// block's stored text, inline markup included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub block_id: String,
    pub start: usize,
    pub end: usize,
    pub quote: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
}

impl Anchor {
    pub fn validate(&self) -> DomainResult<()> {
        let length = self.quote.chars().count();
        if !(1..=MAX_QUOTE_CHARS).contains(&length) {
            return Err(DomainError::validation(format!(
                "a selection holds 1 to {MAX_QUOTE_CHARS} characters"
            )));
        }
        if self.end.checked_sub(self.start) != Some(length) {
            return Err(DomainError::validation(
                "start and end must span the quote, in Unicode code points",
            ));
        }
        let context = [&self.prefix, &self.suffix];
        if context
            .iter()
            .any(|text| text.chars().count() > CONTEXT_CHARS)
        {
            return Err(DomainError::validation(format!(
                "prefix and suffix hold at most {CONTEXT_CHARS} characters"
            )));
        }
        let texts = [&self.block_id, &self.quote, &self.prefix, &self.suffix];
        texts.into_iter().try_for_each(|text| storable(text))
    }

    /// The anchor as it fits `text`, the present text of its block: the quote at
    /// its offsets, or else where the surroundings match best, then the nearest.
    /// The surroundings are taken anew from the text. A quote that does not occur
    /// is a conflict.
    pub fn attach(self, text: &str) -> DomainResult<Self> {
        let text: Vec<char> = text.chars().collect();
        let quote: Vec<char> = self.quote.chars().collect();
        let start = self.locate(&text, &quote).ok_or_else(|| {
            DomainError::Conflict("the selected text is no longer in the block".to_owned())
        })?;
        let end = start + quote.len();
        let before = &text[start.saturating_sub(CONTEXT_CHARS)..start];
        let after = &text[end..text.len().min(end + CONTEXT_CHARS)];
        let attached = Self {
            start,
            end,
            prefix: before.iter().collect(),
            suffix: after.iter().collect(),
            ..self
        };
        attached.validate()?;
        Ok(attached)
    }

    fn locate(&self, text: &[char], quote: &[char]) -> Option<usize> {
        if quote.is_empty() {
            return None;
        }
        if text
            .get(self.start..)
            .is_some_and(|rest| rest.starts_with(quote))
        {
            return Some(self.start);
        }
        let found = text.windows(quote.len()).enumerate();
        let found = found.filter(|(_, window)| *window == quote);
        found.map(|(start, _)| start).min_by_key(|start| {
            let (before, rest) = text.split_at(*start);
            let score = self.matching_context(before, &rest[quote.len()..]);
            (Reverse(score), start.abs_diff(self.start))
        })
    }

    /// How many characters next to a place agree with the recorded surroundings.
    fn matching_context(&self, before: &[char], after: &[char]) -> usize {
        let prefix = self.prefix.chars().rev().zip(before.iter().rev());
        let suffix = self.suffix.chars().zip(after);
        prefix.take_while(|(a, b)| a == *b).count() + suffix.take_while(|(a, b)| a == *b).count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub id: String,
    pub document_id: DocumentId,
    pub author_id: UserId,
    pub anchor: Anchor,
    pub colour: AnnotationColour,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A note that may be stored. A blank one is none.
pub fn valid_note(note: Option<String>) -> DomainResult<Option<String>> {
    let Some(note) = note.filter(|note| !note.trim().is_empty()) else {
        return Ok(None);
    };
    if note.len() > MAX_NOTE_BYTES {
        return Err(DomainError::validation(format!(
            "a note holds at most {MAX_NOTE_BYTES} bytes"
        )));
    }
    storable(&note)?;
    Ok(Some(note))
}

/// PostgreSQL cannot store the null character.
fn storable(text: &str) -> DomainResult<()> {
    if text.contains('\0') {
        return Err(DomainError::validation(
            "text must not contain the null character",
        ));
    }
    Ok(())
}
