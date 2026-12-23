use crate::support::{Server, http};
use cyberarche_application::ports::web_media::{PlaylistVideo, SearchResult, WebMedia};
use cyberarche_providers::DaoBackend;
use serde_json::json;

const TOKEN: &str = "caller-access-token";

fn adapter(server: &Server) -> DaoBackend {
    DaoBackend::new(&server.url, http()).unwrap()
}

#[tokio::test]
async fn search_forwards_bearer_and_maps_results() {
    let results = json!([
        {"position": 1, "title": "T1", "url": "u1", "snippet": "s1"},
        {"position": 2, "title": "T2", "url": "u2", "snippet": ""},
    ]);
    let server = Server::json(200, json!({"answer": "an answer", "results": results})).await;
    let found = adapter(&server)
        .search(TOKEN, "cyberdyne", 5)
        .await
        .unwrap();
    let result = |title: &str, url: &str, snippet: Option<&str>| SearchResult {
        title: title.into(),
        url: url.into(),
        snippet: snippet.map(Into::into),
    };
    assert_eq!(
        found,
        [result("T1", "u1", Some("s1")), result("T2", "u2", None)]
    );
    let request = server.request();
    assert_eq!(request.path, "/api/v1/search");
    assert_eq!(
        request.header("authorization"),
        "Bearer caller-access-token"
    );
    assert_eq!(
        (&*request.query["q"], &*request.query["num"]),
        ("cyberdyne", "5")
    );
}

#[tokio::test]
async fn search_clamps_num_to_bounds() {
    for (limit, sent) in [(999, "20"), (0, "1")] {
        let server = Server::json(200, json!({"results": []})).await;
        assert_eq!(
            adapter(&server).search(TOKEN, "q", limit).await.unwrap(),
            []
        );
        assert_eq!(server.request().query["num"], sent);
    }
}

#[tokio::test]
async fn youtube_transcript_maps_fields_and_lang_param() {
    let body = json!({
        "videoId": "abc123",
        "url": "https://youtu.be/abc123",
        "language": "en",
        "text": "hello world",
    });
    let server = Server::json(200, body).await;
    let adapter = adapter(&server);
    let transcript = adapter
        .youtube_transcript(TOKEN, "abc123", Some("en"))
        .await
        .unwrap();
    assert_eq!(
        (&*transcript.video_id, &*transcript.text),
        ("abc123", "hello world")
    );
    assert_eq!(transcript.lang.as_deref(), Some("en"));
    assert_eq!(transcript.url.as_deref(), Some("https://youtu.be/abc123"));
    assert_eq!(transcript.title, None);
    let request = server.request();
    assert_eq!(request.path, "/api/v1/youtube/transcript");
    assert_eq!(
        request.header("authorization"),
        "Bearer caller-access-token"
    );
    assert_eq!(
        (&*request.query["video"], &*request.query["lang"]),
        ("abc123", "en")
    );
}

#[tokio::test]
async fn youtube_transcript_omits_lang_when_absent() {
    let server = Server::json(200, json!({"videoId": "x", "text": "t"})).await;
    adapter(&server)
        .youtube_transcript(TOKEN, "x", None)
        .await
        .unwrap();
    assert!(!server.request().query.contains_key("lang"));
}

#[tokio::test]
async fn youtube_playlist_maps_videos() {
    let videos = json!([
        {"videoId": "v1", "url": "uu1", "title": "One"},
        {"videoId": "v2", "url": "uu2", "title": "Two"},
    ]);
    let server = Server::json(200, json!({"playlistId": "pl1", "videos": videos})).await;
    let listed = adapter(&server)
        .youtube_playlist(TOKEN, "pl1")
        .await
        .unwrap();
    let video = |id: &str, url: &str, title: &str| PlaylistVideo {
        video_id: id.into(),
        url: url.into(),
        title: Some(title.into()),
    };
    assert_eq!(
        listed,
        [video("v1", "uu1", "One"), video("v2", "uu2", "Two")]
    );
    let request = server.request();
    assert_eq!(request.path, "/api/v1/youtube/playlist");
    assert_eq!(request.query["playlist"], "pl1");
}

/// The agent explains the failure by its status.
#[tokio::test]
async fn http_errors_raise_with_response_attached() {
    for status in [401, 403, 404, 500] {
        let server = Server::json(status, json!({"detail": "nope"})).await;
        let error = adapter(&server).search(TOKEN, "q", 10).await.unwrap_err();
        assert_eq!(error.upstream_status(), Some(status));
    }
}
