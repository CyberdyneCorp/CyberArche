//! The caller's meeting recordings (ai-agent spec). Every call carries the
//! caller's own access token, with which the provider enforces access. It must
//! never be logged or stored.

use crate::error::AppResult;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingSummary {
    pub id: String,
    pub status: String,
    pub captured_at: Option<String>,
    pub headline: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MeetingTranscript {
    pub id: String,
    pub status: String,
    pub captured_at: Option<String>,
    pub headline: Option<String>,
    pub r#abstract: Option<String>,
    pub bullets: Vec<String>,
    pub action_items: Vec<String>,
    pub transcript: Option<String>,
}

/// Refused requests carry an [`UpstreamStatus`](crate::error::UpstreamStatus).
#[async_trait]
pub trait Meetings: Send + Sync {
    async fn list_recordings(
        &self,
        access_token: &str,
        limit: usize,
    ) -> AppResult<Vec<MeetingSummary>>;
    async fn get_recording(&self, access_token: &str, id: &str) -> AppResult<MeetingTranscript>;
    /// Answers a question from all of the caller's meetings.
    async fn ask(&self, access_token: &str, question: &str) -> AppResult<String>;
}
