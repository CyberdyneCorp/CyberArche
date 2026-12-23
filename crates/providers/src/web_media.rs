//! Web search and YouTube through the Cyberdyne DAO backend.

use crate::http::{Api, send_json};
use crate::json::{filled_text, objects, optional_text, text};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::web_media::{PlaylistVideo, SearchResult, Transcript, WebMedia};
use reqwest::Client;
use serde_json::Value;

const MAX_RESULTS: usize = 20;

pub struct DaoBackend(Api);

impl DaoBackend {
    pub fn new(base_url: &str, http: Client) -> AppResult<Self> {
        Ok(Self(Api::new(http, base_url)?))
    }

    async fn get(&self, token: &str, path: &str, query: &[(&str, &str)]) -> AppResult<Value> {
        let request = self.0.http.get(self.0.url(path, &[])).query(query);
        send_json(request.bearer_auth(token)).await
    }
}

#[async_trait]
impl WebMedia for DaoBackend {
    async fn search(
        &self,
        access_token: &str,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<SearchResult>> {
        let limit = limit.clamp(1, MAX_RESULTS).to_string();
        let query = [("q", query), ("num", &limit)];
        let answer = self.get(access_token, "api/v1/search", &query).await?;
        let results = objects(&answer, "results").map(|result| SearchResult {
            title: text(result, "title"),
            url: text(result, "url"),
            snippet: filled_text(result, "snippet"),
        });
        Ok(results.collect())
    }

    async fn youtube_transcript(
        &self,
        access_token: &str,
        video: &str,
        lang: Option<&str>,
    ) -> AppResult<Transcript> {
        let mut query = vec![("video", video)];
        query.extend(
            lang.filter(|lang| !lang.is_empty())
                .map(|lang| ("lang", lang)),
        );
        let path = "api/v1/youtube/transcript";
        let answer = self.get(access_token, path, &query).await?;
        Ok(Transcript {
            video_id: text(&answer, "videoId"),
            text: text(&answer, "text"),
            title: optional_text(&answer, "title"),
            lang: optional_text(&answer, "language"),
            url: optional_text(&answer, "url"),
        })
    }

    async fn youtube_playlist(
        &self,
        access_token: &str,
        playlist: &str,
    ) -> AppResult<Vec<PlaylistVideo>> {
        let path = "api/v1/youtube/playlist";
        let answer = self
            .get(access_token, path, &[("playlist", playlist)])
            .await?;
        let videos = objects(&answer, "videos").map(|video| PlaylistVideo {
            video_id: text(video, "videoId"),
            url: text(video, "url"),
            title: optional_text(video, "title"),
        });
        Ok(videos.collect())
    }
}
