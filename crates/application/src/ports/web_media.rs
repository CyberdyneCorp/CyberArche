//! Web search and YouTube (ai-agent spec). Every call carries the caller's own
//! access token. It must never be logged or stored.

use crate::error::AppResult;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Transcript {
    pub video_id: String,
    pub text: String,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistVideo {
    pub video_id: String,
    pub url: String,
    pub title: Option<String>,
}

/// Videos and playlists are given by URL or id. Refused requests carry an
/// [`UpstreamStatus`](crate::error::UpstreamStatus).
#[async_trait]
pub trait WebMedia: Send + Sync {
    async fn search(
        &self,
        access_token: &str,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<SearchResult>>;
    async fn youtube_transcript(
        &self,
        access_token: &str,
        video: &str,
        lang: Option<&str>,
    ) -> AppResult<Transcript>;
    async fn youtube_playlist(
        &self,
        access_token: &str,
        playlist: &str,
    ) -> AppResult<Vec<PlaylistVideo>>;
}
