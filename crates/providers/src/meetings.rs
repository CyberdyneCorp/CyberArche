//! Cyberflies, the meeting transcription service.

use crate::http::{Api, send_json};
use crate::json::{filled_text, list, objects, optional_text, text};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::meetings::{MeetingSummary, MeetingTranscript, Meetings};
use cyberarche_domain::pyvalue::py_str;
use reqwest::Client;
use serde_json::{Value, json};

const MAX_RECORDINGS: usize = 100;

pub struct Cyberflies(Api);

impl Cyberflies {
    pub fn new(base_url: &str, http: Client) -> AppResult<Self> {
        Ok(Self(Api::new(http, base_url)?))
    }
}

#[async_trait]
impl Meetings for Cyberflies {
    async fn list_recordings(
        &self,
        access_token: &str,
        limit: usize,
    ) -> AppResult<Vec<MeetingSummary>> {
        let request = self.0.http.get(self.0.url("api/v1/recordings", &[]));
        let request = request.query(&[("limit", limit.clamp(1, MAX_RECORDINGS))]);
        let answer = send_json(request.bearer_auth(access_token)).await?;
        Ok(objects(&answer, "items").map(read_summary).collect())
    }

    async fn get_recording(&self, access_token: &str, id: &str) -> AppResult<MeetingTranscript> {
        let request = self.0.http.get(self.0.url("api/v1/recordings/{}", &[id]));
        let recording = send_json(request.bearer_auth(access_token)).await?;
        Ok(read_transcript(&recording))
    }

    async fn ask(&self, access_token: &str, question: &str) -> AppResult<String> {
        let body = json!({"messages": [{"role": "user", "content": question}]});
        let request = self.0.http.post(self.0.url("api/v1/chat", &[]));
        let answer = send_json(request.bearer_auth(access_token).json(&body)).await?;
        let reply = filled_text(&answer, "reply");
        Ok(reply.map_or_else(|| "(no answer)".to_owned(), |reply| reply.trim().to_owned()))
    }
}

fn captured_at(recording: &Value) -> Option<String> {
    let captured_at = filled_text(recording, "captured_at");
    captured_at.or_else(|| optional_text(recording, "created_at"))
}

fn read_summary(recording: &Value) -> MeetingSummary {
    MeetingSummary {
        id: text(recording, "id"),
        status: text(recording, "status"),
        captured_at: captured_at(recording),
        headline: optional_text(&recording["summary"], "headline"),
    }
}

fn read_transcript(recording: &Value) -> MeetingTranscript {
    let summary = &recording["summary"];
    let filled = |text: String| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    let bullets = list(summary, "bullets").iter().map(py_str);
    let actions = objects(summary, "action_items").filter_map(|item| filled_text(item, "text"));
    MeetingTranscript {
        id: text(recording, "id"),
        status: text(recording, "status"),
        captured_at: captured_at(recording),
        headline: optional_text(summary, "headline"),
        r#abstract: optional_text(summary, "abstract"),
        bullets: bullets.filter_map(filled).collect(),
        action_items: actions.map(|text| text.trim().to_owned()).collect(),
        transcript: optional_text(&recording["transcription"], "text"),
    }
}
