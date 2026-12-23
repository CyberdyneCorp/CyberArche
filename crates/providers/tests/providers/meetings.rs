use crate::support::{Server, http};
use axum::http::Method;
use cyberarche_application::ports::meetings::{MeetingSummary, MeetingTranscript, Meetings};
use cyberarche_providers::Cyberflies;
use serde_json::{Value, json};

fn adapter(server: &Server) -> Cyberflies {
    Cyberflies::new(&server.url, http()).unwrap()
}

async fn list(body: Value) -> Vec<MeetingSummary> {
    let server = Server::json(200, body).await;
    adapter(&server).list_recordings("t", 20).await.unwrap()
}

async fn list_one(recording: Value) -> MeetingSummary {
    let mut recordings = list(json!({"items": [recording]})).await;
    assert_eq!(recordings.len(), 1);
    recordings.remove(0)
}

async fn get(recording: Value) -> MeetingTranscript {
    let server = Server::json(200, recording).await;
    adapter(&server).get_recording("t", "rec-0").await.unwrap()
}

#[tokio::test]
async fn list_recordings_maps_items_and_sends_bearer() {
    let recording = json!({
        "id": "rec-1",
        "status": "done",
        "captured_at": "2026-07-01T10:00:00Z",
        "summary": {"headline": "Weekly sync"},
    });
    let server = Server::json(200, json!({"items": [recording]})).await;
    let recordings = adapter(&server).list_recordings("tok-1", 20).await.unwrap();
    let expected = MeetingSummary {
        id: "rec-1".into(),
        status: "done".into(),
        captured_at: Some("2026-07-01T10:00:00Z".into()),
        headline: Some("Weekly sync".into()),
    };
    assert_eq!(recordings, [expected]);
    let request = server.request();
    assert_eq!(request.path, "/api/v1/recordings");
    assert_eq!(request.header("authorization"), "Bearer tok-1");
    assert_eq!(request.query["limit"], "20");
}

async fn sent_limit(limit: usize) -> String {
    let server = Server::json(200, json!({"items": []})).await;
    assert_eq!(
        adapter(&server).list_recordings("t", limit).await.unwrap(),
        []
    );
    server.request().query["limit"].clone()
}

#[tokio::test]
async fn list_recordings_clamps_limit_to_at_most_100() {
    assert_eq!(sent_limit(500).await, "100");
}

#[tokio::test]
async fn list_recordings_clamps_limit_to_at_least_1() {
    assert_eq!(sent_limit(0).await, "1");
}

#[tokio::test]
async fn list_recordings_skips_non_dict_items() {
    let items = json!(["junk", 42, null, {"id": "rec-2", "status": "done"}]);
    let recordings = list(json!({"items": items})).await;
    let ids: Vec<_> = recordings.iter().map(|recording| &*recording.id).collect();
    assert_eq!(ids, ["rec-2"]);
}

#[tokio::test]
async fn list_recordings_tolerates_missing_items_key() {
    assert_eq!(list(json!({})).await, []);
}

#[tokio::test]
async fn list_recordings_falls_back_to_created_at() {
    let recording = list_one(json!({"id": "r", "created_at": "2026-06-30T09:00:00Z"})).await;
    assert_eq!(
        recording.captured_at.as_deref(),
        Some("2026-06-30T09:00:00Z")
    );
}

#[tokio::test]
async fn list_recordings_ignores_non_dict_summary() {
    let recording = list_one(json!({"id": "r", "summary": "not-a-dict"})).await;
    assert_eq!((recording.headline, recording.captured_at), (None, None));
}

#[tokio::test]
async fn list_recordings_defaults_missing_id_and_status_to_empty() {
    let empty = MeetingSummary {
        id: String::new(),
        status: String::new(),
        captured_at: None,
        headline: None,
    };
    assert_eq!(list_one(json!({})).await, empty);
}

#[tokio::test]
async fn list_recordings_raises_on_auth_failure() {
    let server = Server::json(401, json!({"detail": "nope"})).await;
    let error = adapter(&server)
        .list_recordings("bad-token", 20)
        .await
        .unwrap_err();
    assert_eq!(error.upstream_status(), Some(401));
}

#[tokio::test]
async fn base_url_trailing_slash_is_stripped() {
    let server = Server::json(200, json!({"items": []})).await;
    for suffix in ["/", "/prefix/", "/prefix"] {
        let url = format!("{}{suffix}", server.url);
        let adapter = Cyberflies::new(&url, http()).unwrap();
        adapter.list_recordings("t", 20).await.unwrap();
    }
    let requests = server.requests();
    let paths: Vec<_> = requests.iter().map(|request| &*request.path).collect();
    let prefixed = "/prefix/api/v1/recordings";
    assert_eq!(paths, ["/api/v1/recordings", prefixed, prefixed]);
}

#[tokio::test]
async fn get_recording_maps_full_transcript() {
    let recording = json!({
        "id": "rec-9",
        "status": "done",
        "captured_at": "2026-07-02T15:00:00Z",
        "summary": {
            "headline": "Planning",
            "abstract": "We planned things.",
            "bullets": ["  first  ", "second", "   ", ""],
            "action_items": [
                {"text": "  ship it  "},
                {"text": ""},
                {"no_text": true},
                "not-a-dict",
                {"text": "review PR"},
            ],
        },
        "transcription": {"text": "hello world"},
    });
    let server = Server::json(200, recording).await;
    let transcript = adapter(&server)
        .get_recording("tok-9", "rec-9")
        .await
        .unwrap();
    let expected = MeetingTranscript {
        id: "rec-9".into(),
        status: "done".into(),
        captured_at: Some("2026-07-02T15:00:00Z".into()),
        headline: Some("Planning".into()),
        r#abstract: Some("We planned things.".into()),
        bullets: vec!["first".into(), "second".into()],
        action_items: vec!["ship it".into(), "review PR".into()],
        transcript: Some("hello world".into()),
    };
    assert_eq!(transcript, expected);
    let request = server.request();
    assert_eq!(request.path, "/api/v1/recordings/rec-9");
    assert_eq!(request.header("authorization"), "Bearer tok-9");
}

#[tokio::test]
async fn get_recording_tolerates_missing_summary_and_transcription() {
    let expected = MeetingTranscript {
        id: "rec-0".into(),
        status: "processing".into(),
        ..MeetingTranscript::default()
    };
    assert_eq!(
        get(json!({"id": "rec-0", "status": "processing"})).await,
        expected
    );
}

#[tokio::test]
async fn get_recording_ignores_non_dict_summary_and_transcription() {
    let recording = json!({
        "id": "rec-0",
        "status": "done",
        "created_at": "2026-06-01T00:00:00Z",
        "summary": ["wrong shape"],
        "transcription": "wrong shape",
    });
    let expected = MeetingTranscript {
        id: "rec-0".into(),
        status: "done".into(),
        captured_at: Some("2026-06-01T00:00:00Z".into()),
        ..MeetingTranscript::default()
    };
    assert_eq!(get(recording).await, expected);
}

async fn refused_recording(status: u16) -> Option<u16> {
    let server = Server::json(status, json!({"detail": "no"})).await;
    let refused = adapter(&server).get_recording("t", "someone-elses").await;
    refused.unwrap_err().upstream_status()
}

#[tokio::test]
async fn get_recording_raises_on_not_found() {
    assert_eq!(refused_recording(404).await, Some(404));
}

#[tokio::test]
async fn get_recording_raises_on_forbidden() {
    assert_eq!(refused_recording(403).await, Some(403));
}

/// The model chooses the id.
#[tokio::test]
async fn a_recording_id_cannot_lead_to_another_endpoint() {
    let server = Server::json(200, json!({})).await;
    adapter(&server)
        .get_recording("t", "../users?x=1#y")
        .await
        .unwrap();
    let path = server.request().path;
    assert_eq!(path, "/api/v1/recordings/..%2Fusers%3Fx=1%23y");
}

#[tokio::test]
async fn ask_posts_question_and_returns_trimmed_reply() {
    let server = Server::json(200, json!({"reply": "  we shipped it  "})).await;
    let answer = adapter(&server)
        .ask("tok-a", "what changed?")
        .await
        .unwrap();
    assert_eq!(answer, "we shipped it");
    let request = server.request();
    assert_eq!(
        (request.method.clone(), &*request.path),
        (Method::POST, "/api/v1/chat")
    );
    assert_eq!(request.header("authorization"), "Bearer tok-a");
    let question = json!({"messages": [{"role": "user", "content": "what changed?"}]});
    assert_eq!(request.json(), question);
}

async fn answer(body: Value) -> String {
    let server = Server::json(200, body).await;
    adapter(&server).ask("t", "q").await.unwrap()
}

#[tokio::test]
async fn ask_without_reply_returns_placeholder() {
    assert_eq!(answer(json!({})).await, "(no answer)");
}

#[tokio::test]
async fn ask_with_empty_reply_returns_placeholder() {
    assert_eq!(answer(json!({"reply": ""})).await, "(no answer)");
}

#[tokio::test]
async fn ask_raises_on_server_error() {
    let server = Server::json(500, json!({"detail": "boom"})).await;
    let error = adapter(&server).ask("t", "q").await.unwrap_err();
    assert_eq!(error.upstream_status(), Some(500));
}
