//! Turns a meeting recording into a structured document (ai-agent spec).
//!
//! The recording is read with the caller's own access token, so the meeting
//! service decides what they may see.

use super::agent::{AgentUseCases, answer_blocks};
use super::documents::{CreateDocument, DocumentUseCases};
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::llm::{Llm, LlmMessage};
use crate::ports::meetings::{MeetingSummary, MeetingTranscript, Meetings};
use crate::ports::telemetry::IdGenerator;
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{TeamspaceId, WorkspaceId};
use std::sync::Arc;

const TITLE_CHARS: usize = 200;
const DEFAULT_TITLE: &str = "Meeting notes";

const SYSTEM_PROMPT: &str = "You turn a meeting transcript into a clean structured document. \
    Output GitHub-flavored markdown with these sections as `##` headings in order: Summary, Key \
    Points, Decisions, Action Items. Use bullet lists. Be faithful to the transcript; if a \
    section has nothing, write '_None._'. Output only the document, no preamble.";

#[derive(Debug, Clone)]
pub struct NotesTarget {
    pub workspace_id: WorkspaceId,
    pub teamspace_id: Option<TeamspaceId>,
}

pub struct MeetingNotesUseCases {
    pub meetings: Option<Arc<dyn Meetings>>,
    pub llm: Arc<dyn Llm>,
    pub documents: Arc<DocumentUseCases>,
    pub agent: Arc<AgentUseCases>,
    pub ids: Arc<dyn IdGenerator>,
}

impl MeetingNotesUseCases {
    pub async fn list_recordings(
        &self,
        access_token: &str,
        limit: usize,
    ) -> AppResult<Vec<MeetingSummary>> {
        let meetings = self.meetings(access_token)?;
        meetings.list_recordings(access_token, limit).await
    }

    pub async fn create_from_recording(
        &self,
        caller: &CallerContext,
        target: NotesTarget,
        recording_id: &str,
        access_token: &str,
    ) -> AppResult<Document> {
        let meetings = self.meetings(access_token)?;
        let recording = meetings.get_recording(access_token, recording_id).await?;
        let notes = self.llm.complete(&prompt(&recording), &[], None).await?;
        let new = CreateDocument {
            workspace_id: target.workspace_id,
            title: title(&recording),
            parent_id: None,
            teamspace_id: target.teamspace_id,
            folder_id: None,
        };
        let document = self.documents.create(caller, new).await?;
        let blocks = answer_blocks(self.ids.as_ref(), &notes.text);
        if !blocks.is_empty() {
            self.agent
                .apply_blocks(caller, &document.id, &blocks)
                .await?;
        }
        Ok(document)
    }

    fn meetings(&self, access_token: &str) -> AppResult<&dyn Meetings> {
        let meetings = self
            .meetings
            .as_deref()
            .ok_or_else(|| AppError::validation("meeting transcripts are not configured"))?;
        if access_token.is_empty() {
            return Err(AppError::not_authenticated(
                "sign in required to access meetings",
            ));
        }
        Ok(meetings)
    }
}

fn title(recording: &MeetingTranscript) -> String {
    let headline = recording.headline.as_deref().unwrap_or_default().trim();
    match headline {
        "" => DEFAULT_TITLE.to_owned(),
        headline => headline.chars().take(TITLE_CHARS).collect(),
    }
}

/// The transcript, with the service's own summary as a hint.
fn prompt(recording: &MeetingTranscript) -> [LlmMessage; 2] {
    let mut parts = Vec::new();
    let filled = |text: &'_ Option<String>| text.clone().filter(|text| !text.is_empty());
    if let Some(summary) = filled(&recording.r#abstract) {
        parts.push(format!("Provider summary (hint): {summary}"));
    }
    let hints = [
        ("key points", &recording.bullets),
        ("action items", &recording.action_items),
    ];
    for (name, items) in hints {
        if !items.is_empty() {
            let items: Vec<String> = items.iter().map(|item| format!("- {item}")).collect();
            parts.push(format!("Provider {name} (hint):\n{}", items.join("\n")));
        }
    }
    let transcript =
        filled(&recording.transcript).unwrap_or_else(|| "(no transcript available)".to_owned());
    parts.push(format!("Transcript (source of truth):\n{transcript}"));
    [
        LlmMessage::System(SYSTEM_PROMPT.to_owned()),
        LlmMessage::User(parts.join("\n\n")),
    ]
}
