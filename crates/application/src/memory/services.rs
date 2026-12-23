//! Scripted stand-ins for the services behind the agent's tools. They record
//! what they were asked, and `set_failure` makes the next calls fail.

use crate::error::{AppError, AppResult};
use crate::ports::code_exec::{CodeExecution, CodeExecutionResult, CodeImage};
use crate::ports::images::{GeneratedImage, ImageGeneration};
use crate::ports::meetings::{MeetingSummary, MeetingTranscript, Meetings};
use crate::ports::web_media::{PlaylistVideo, SearchResult, Transcript, WebMedia};
use async_trait::async_trait;
use parking_lot::Mutex;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Default)]
struct Recorder {
    /// The access token and main argument of every call.
    calls: Mutex<Vec<(String, String)>>,
    failure: Mutex<Option<String>>,
}

impl Recorder {
    fn record(&self, token: &str, argument: &str) -> AppResult<()> {
        self.calls
            .lock()
            .push((token.to_owned(), argument.to_owned()));
        match &*self.failure.lock() {
            Some(message) => Err(AppError::Internal(anyhow::anyhow!("{message}"))),
            None => Ok(()),
        }
    }

    fn arguments(&self) -> Vec<String> {
        let calls = self.calls.lock();
        calls.iter().map(|(_, argument)| argument.clone()).collect()
    }
}

macro_rules! scripted {
    ($($name:ident),+) => {$(
        #[derive(Debug, Default)]
        pub struct $name(Recorder);

        impl $name {
            pub fn set_failure(&self, message: &str) {
                *self.0.failure.lock() = Some(message.to_owned());
            }
        }
    )+};
}

scripted!(
    ScriptedImages,
    ScriptedCode,
    ScriptedMeetings,
    ScriptedWebMedia
);

impl ScriptedImages {
    pub fn prompts(&self) -> Vec<String> {
        self.0.arguments()
    }
}

impl ScriptedCode {
    pub fn runs(&self) -> Vec<String> {
        self.0.arguments()
    }
}

impl ScriptedMeetings {
    /// The access token and argument of every call.
    pub fn calls(&self) -> Vec<(String, String)> {
        self.0.calls.lock().clone()
    }
}

impl ScriptedWebMedia {
    /// The access token and argument of every call.
    pub fn calls(&self) -> Vec<(String, String)> {
        self.0.calls.lock().clone()
    }
}

#[async_trait]
impl ImageGeneration for ScriptedImages {
    async fn generate(&self, prompt: &str, _size: &str) -> AppResult<GeneratedImage> {
        self.0.record("", prompt)?;
        Ok(GeneratedImage {
            content: PNG.to_vec(),
            content_type: "image/png".to_owned(),
        })
    }
}

#[async_trait]
impl CodeExecution for ScriptedCode {
    async fn run(&self, code: &str) -> AppResult<CodeExecutionResult> {
        self.0.record("", code)?;
        Ok(CodeExecutionResult {
            success: true,
            stdout: "mean=2.0\n".to_owned(),
            result: Some("None".to_owned()),
            images: vec![CodeImage {
                filename: "figure_1.png".to_owned(),
                content: PNG.to_vec(),
                content_type: "image/png".to_owned(),
            }],
            ..CodeExecutionResult::default()
        })
    }
}

const CAPTURED_AT: &str = "2026-07-01T10:00:00Z";
const HEADLINE: &str = "Weekly standup";

#[async_trait]
impl Meetings for ScriptedMeetings {
    async fn list_recordings(
        &self,
        access_token: &str,
        _limit: usize,
    ) -> AppResult<Vec<MeetingSummary>> {
        self.0.record(access_token, "")?;
        Ok(vec![MeetingSummary {
            id: "rec-1".to_owned(),
            status: "ready".to_owned(),
            captured_at: Some(CAPTURED_AT.to_owned()),
            headline: Some(HEADLINE.to_owned()),
        }])
    }

    async fn get_recording(&self, access_token: &str, id: &str) -> AppResult<MeetingTranscript> {
        self.0.record(access_token, id)?;
        Ok(MeetingTranscript {
            id: id.to_owned(),
            status: "ready".to_owned(),
            captured_at: Some(CAPTURED_AT.to_owned()),
            headline: Some(HEADLINE.to_owned()),
            r#abstract: Some("The team synced on the roadmap.".to_owned()),
            bullets: ["Shipped the editor", "Planned Q3"]
                .map(str::to_owned)
                .to_vec(),
            action_items: vec!["Alice: draft the spec".to_owned()],
            transcript: Some("Alice: hello everyone. Bob: hi.".to_owned()),
        })
    }

    async fn ask(&self, access_token: &str, question: &str) -> AppResult<String> {
        self.0.record(access_token, question)?;
        Ok("Across your meetings: the roadmap was approved.".to_owned())
    }
}

#[async_trait]
impl WebMedia for ScriptedWebMedia {
    async fn search(
        &self,
        access_token: &str,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<SearchResult>> {
        self.0.record(access_token, query)?;
        let result = |title: &str, number: usize, snippet: Option<&str>| SearchResult {
            title: title.to_owned(),
            url: format!("https://a.test/{number}"),
            snippet: snippet.map(str::to_owned),
        };
        let mut results = vec![result("First", 1, Some("one")), result("Second", 2, None)];
        results.truncate(limit);
        Ok(results)
    }

    async fn youtube_transcript(
        &self,
        access_token: &str,
        video: &str,
        lang: Option<&str>,
    ) -> AppResult<Transcript> {
        self.0.record(access_token, video)?;
        Ok(Transcript {
            video_id: video.to_owned(),
            text: "Hello and welcome to the talk.".to_owned(),
            title: Some("A talk".to_owned()),
            lang: Some(lang.unwrap_or("en").to_owned()),
            url: None,
        })
    }

    async fn youtube_playlist(
        &self,
        access_token: &str,
        playlist: &str,
    ) -> AppResult<Vec<PlaylistVideo>> {
        self.0.record(access_token, playlist)?;
        let episodes = [1, 2].map(|number| PlaylistVideo {
            video_id: format!("v{number}"),
            url: format!("https://y.test/v{number}"),
            title: Some(format!("Ep {number}")),
        });
        Ok(episodes.to_vec())
    }
}
