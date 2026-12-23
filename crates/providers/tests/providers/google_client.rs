//! google-workspace-connector spec: what is sent to Google and how its answers
//! are read.

use crate::support::{DOWN, Request, Server, http, json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{TimeDelta, Utc};
use cyberarche_application::ports::google_workspace::{GoogleWorkspace, NewCalendarEvent};
use cyberarche_domain::google_workspace::{BusyPeriod, CalendarEvent, DriveFile, GmailMessage};
use cyberarche_providers::{GoogleClient, GoogleConfig, GoogleHosts};
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::HashMap;

fn client(url: &str) -> GoogleClient {
    let config = GoogleConfig {
        client_id: "id".into(),
        client_secret: "secret".into(),
        redirect_uri: "https://app.test/callback".into(),
    };
    let hosts = GoogleHosts {
        accounts: GoogleHosts::default().accounts,
        oauth: url.into(),
        gmail: url.into(),
        www: url.into(),
        docs: url.into(),
        sheets: url.into(),
        slides: url.into(),
    };
    GoogleClient::new(config, &hosts, &http()).unwrap()
}

fn assert_authorized(request: &Request) {
    assert_eq!(request.header("authorization"), "Bearer tok");
}

#[test]
fn the_real_hosts_are_the_default() {
    let hosts = GoogleHosts::default();
    assert_eq!(hosts.oauth, "https://oauth2.googleapis.com");
    assert_eq!(hosts.www, "https://www.googleapis.com");
}

#[tokio::test]
async fn consent_url_asks_for_the_scopes_offline() {
    let url = Url::parse(&client(DOWN).consent_url("st&1", &["a/b", "c"])).unwrap();
    let base = "https://accounts.google.com/o/oauth2/v2/auth?";
    assert!(url.as_str().starts_with(base));
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    let expected = [
        ("client_id", "id"),
        ("redirect_uri", "https://app.test/callback"),
        ("response_type", "code"),
        ("scope", "a/b c"),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("include_granted_scopes", "true"),
        ("state", "st&1"),
    ];
    assert_eq!(query, expected.map(|(k, v)| (k.into(), v.into())).into());
}

#[tokio::test]
async fn a_code_is_exchanged_for_tokens() {
    let body = json!({"access_token": "a", "refresh_token": "r", "scope": "x y"});
    let server = Server::json(200, body).await;
    let tokens = client(&server.url).exchange_code("c0de").await.unwrap();
    assert_eq!((&*tokens.access_token, &*tokens.refresh_token), ("a", "r"));
    assert_eq!(tokens.scopes, ["x", "y"]);
    let lifetime = tokens.expires_at - Utc::now();
    assert!((TimeDelta::seconds(3590)..=TimeDelta::seconds(3600)).contains(&lifetime));
    let request = server.request();
    assert_eq!(request.path, "/token");
    let expected = [
        ("grant_type", "authorization_code"),
        ("code", "c0de"),
        ("redirect_uri", "https://app.test/callback"),
        ("client_id", "id"),
        ("client_secret", "secret"),
    ];
    assert_eq!(
        request.form(),
        expected.map(|(k, v)| (k.into(), v.into())).into()
    );
}

#[tokio::test]
async fn a_refresh_keeps_the_refresh_token_unless_there_is_a_new_one() {
    for (sent, expected) in [(Value::Null, "old"), (json!("new"), "new")] {
        let body = json!({"access_token": "a", "refresh_token": sent, "expires_in": 60});
        let server = Server::json(200, body).await;
        let tokens = client(&server.url).refresh("old").await.unwrap();
        assert_eq!(tokens.refresh_token, expected);
        assert_eq!(server.request().form()["refresh_token"], "old");
    }
    let server = Server::json(400, json!({"error": "invalid_grant"})).await;
    let revoked = client(&server.url).refresh("old").await;
    assert_eq!(revoked.err().unwrap().upstream_status(), Some(400));
}

#[tokio::test]
async fn revoking_never_fails() {
    client(DOWN).revoke("tok").await.unwrap();
    let server = Server::json(400, json!({})).await;
    client(&server.url).revoke("tok").await.unwrap();
    let request = server.request();
    assert_eq!(
        (&*request.path, &*request.form()["token"]),
        ("/revoke", "tok")
    );
}

#[tokio::test]
async fn gmail_search_reads_every_message() {
    let text = URL_SAFE_NO_PAD.encode("Olá, até já?>");
    let server = Server::start(move |request| match request.path.as_str() {
        "/gmail/v1/users/me/messages" => json(200, json!({"messages": [{"id": "m1"}]})),
        _ => {
            let headers = json!([
                {"name": "SUBJECT", "value": "Hi"},
                {"name": "From", "value": "ada@acme.test"},
            ]);
            let parts = json!([
                {"mimeType": "text/html", "body": {"data": "eA"}},
                {"mimeType": "text/plain", "body": {"data": text}},
            ]);
            let payload = json!({"headers": headers, "parts": parts});
            let message = json!({"id": "m1", "threadId": "t1", "snippet": "Olá"});
            let mut message = message;
            message["payload"] = payload;
            json(200, message)
        }
    });
    let server = server.await;
    let found = client(&server.url)
        .gmail_search("tok", "from:ada")
        .await
        .unwrap();
    let expected = GmailMessage {
        id: "m1".into(),
        thread_id: "t1".into(),
        subject: "Hi".into(),
        sender: "ada@acme.test".into(),
        snippet: "Olá".into(),
        body: "Olá, até já?>".into(),
    };
    assert_eq!(found, [expected]);
    let [search, read] = &server.requests()[..] else {
        panic!("two requests expected")
    };
    assert_authorized(search);
    assert_eq!(
        (&*search.query["q"], &*search.query["maxResults"]),
        ("from:ada", "10")
    );
    assert_eq!(read.path, "/gmail/v1/users/me/messages/m1");
    assert_eq!(read.query["format"], "full");
}

#[tokio::test]
async fn a_message_without_content_is_read_with_the_requested_id() {
    let server = Server::json(200, json!({})).await;
    let message = client(&server.url).gmail_read("tok", "m9").await.unwrap();
    assert_eq!((&*message.id, &*message.body), ("m9", ""));
}

#[tokio::test]
async fn calendar_events_have_a_time_or_a_date() {
    let items = json!([
        {
            "id": "e1",
            "summary": "Sync",
            "start": {"dateTime": "2026-07-01T10:00:00Z"},
            "end": {"dateTime": "2026-07-01T11:00:00Z"},
            "attendees": [{"email": "a@x"}],
        },
        {"id": "e2", "start": {"date": "2026-07-02"}, "end": {"date": "2026-07-03"}},
    ]);
    let server = Server::json(200, json!({"items": items})).await;
    let events = client(&server.url)
        .calendar_list("tok", "from", "to")
        .await
        .unwrap();
    let event = |id: &str, summary: &str, start: &str, end: &str| CalendarEvent {
        id: id.into(),
        summary: summary.into(),
        start: start.into(),
        end: end.into(),
        attendees: Vec::new(),
    };
    let mut sync = event("e1", "Sync", "2026-07-01T10:00:00Z", "2026-07-01T11:00:00Z");
    sync.attendees.push("a@x".into());
    let whole_day = event("e2", "(no title)", "2026-07-02", "2026-07-03");
    assert_eq!(events, [sync, whole_day]);
    let request = server.request();
    assert_authorized(&request);
    assert_eq!(request.path, "/calendar/v3/calendars/primary/events");
    let expected = [
        ("timeMin", "from"),
        ("timeMax", "to"),
        ("singleEvents", "true"),
        ("orderBy", "startTime"),
    ];
    assert_eq!(
        request.query,
        expected.map(|(k, v)| (k.into(), v.into())).into()
    );
}

#[tokio::test]
async fn busy_periods_come_from_the_primary_calendar() {
    let calendars = json!({"primary": {"busy": [{"start": "a", "end": "b"}]}});
    let server = Server::json(200, json!({"calendars": calendars})).await;
    let busy = client(&server.url)
        .calendar_free_busy("tok", "from", "to")
        .await
        .unwrap();
    let period = BusyPeriod {
        start: "a".into(),
        end: "b".into(),
    };
    assert_eq!(busy, [period]);
    let request = server.request();
    assert_eq!(request.path, "/calendar/v3/freeBusy");
    let body = json!({"timeMin": "from", "timeMax": "to", "items": [{"id": "primary"}]});
    assert_eq!(request.json(), body);
}

#[tokio::test]
async fn creating_an_event_returns_its_id() {
    let server = Server::json(200, json!({"id": "e9"})).await;
    let event = NewCalendarEvent {
        summary: "Sync".into(),
        start: "s".into(),
        end: "e".into(),
        attendees: vec!["a@x".into()],
    };
    let id = client(&server.url)
        .calendar_create_event("tok", &event)
        .await
        .unwrap();
    assert_eq!(id, "e9");
    let expected = json!({
        "summary": "Sync",
        "start": {"dateTime": "s"},
        "end": {"dateTime": "e"},
        "attendees": [{"email": "a@x"}],
    });
    assert_eq!(server.request().json(), expected);
}

/// Python did not escape quotes, so Google refused such searches.
#[tokio::test]
async fn drive_search_escapes_quotes() {
    let file = json!({"id": "f", "name": "n", "mimeType": "m", "webViewLink": "w"});
    let server = Server::json(200, json!({"files": [file]})).await;
    let files = client(&server.url)
        .drive_search("tok", r"Ada's \ plan")
        .await
        .unwrap();
    let expected = DriveFile {
        id: "f".into(),
        name: "n".into(),
        mime_type: "m".into(),
        web_link: "w".into(),
    };
    assert_eq!(files, [expected]);
    let query = server.request().query;
    assert_eq!(query["q"], r"name contains 'Ada\'s \\ plan'");
    assert_eq!(query["pageSize"], "10");
}

#[tokio::test]
async fn a_document_becomes_blocks() {
    let runs = |texts: &[&str]| -> Value {
        let runs = texts
            .iter()
            .map(|text| json!({"textRun": {"content": text}}));
        runs.collect()
    };
    let heading = json!({"namedStyleType": "HEADING_3"});
    let content = json!([
        {"sectionBreak": {}},
        {"paragraph": {"elements": runs(&["Ti", "tle\n"]), "paragraphStyle": heading}},
        {"paragraph": {"elements": runs(&["item\n"]), "bullet": {}}},
        {"paragraph": {"elements": runs(&["\n"])}},
        {"paragraph": {"elements": runs(&["text\n"])}},
    ]);
    let server = Server::json(200, json!({"body": {"content": content}})).await;
    let blocks = client(&server.url).import_doc("tok", "d1").await.unwrap();
    let expected = [
        json!({"type": "heading", "data": {"text": "Title", "level": 3}}),
        json!({"type": "bulleted_list", "data": {"text": "item"}}),
        json!({"type": "paragraph", "data": {"text": "text"}}),
    ];
    assert_eq!(blocks, expected);
    assert_eq!(server.request().path, "/v1/documents/d1");
}

#[tokio::test]
async fn sheets_are_read_as_tab_separated_text() {
    for (range, path) in [("", "A1:Z100"), ("Plan 1!A1:B2", "Plan%201!A1:B2")] {
        let server = Server::json(200, json!({"values": [["a", 1], [], ["b"]]})).await;
        let text = client(&server.url)
            .sheets_read("tok", "s1", range)
            .await
            .unwrap();
        assert_eq!(text, "a\t1\n\nb");
        assert_eq!(
            server.request().path,
            format!("/v4/spreadsheets/s1/values/{path}")
        );
    }
}

#[tokio::test]
async fn slides_with_text_become_numbered_lines() {
    let shape = |texts: &[&str]| -> Value {
        let runs = texts
            .iter()
            .map(|text| json!({"textRun": {"content": text}}));
        json!({"shape": {"text": {"textElements": runs.collect::<Vec<_>>()}}})
    };
    let slides = json!([
        {"pageElements": [shape(&["Hello\n", " "]), shape(&["world"])]},
        {"pageElements": [{"image": {}}]},
        {"pageElements": [shape(&["End"])]},
    ]);
    let server = Server::json(200, json!({"slides": slides})).await;
    let text = client(&server.url).slides_read("tok", "p1").await.unwrap();
    assert_eq!(text, "Slide 1: Hello world\nSlide 3: End");
    assert_eq!(server.request().path, "/v1/presentations/p1");
}
