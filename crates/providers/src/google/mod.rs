//! Google's OAuth flow and REST APIs (google-workspace-connector spec). Tokens
//! are passed in and out, and never stored or logged here.

mod read;

use crate::http::{Api, send, send_json};
use crate::json::{filled_text, list, objects, text};
use anyhow::Context;
use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::ports::google_workspace::{
    GoogleTokens, GoogleWorkspace, NewCalendarEvent,
};
use cyberarche_domain::google_workspace::{
    BusyPeriod, CalendarEvent, DriveFile, GmailMessage, map_doc_elements,
};
use reqwest::{Client, Url};
use serde_json::{Value, json};

const MAX_RESULTS: usize = 10;
const DEFAULT_LIFETIME: i64 = 3600;
const DEFAULT_RANGE: &str = "A1:Z100";

#[derive(Clone)]
pub struct GoogleConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
}

/// The base URLs of the APIs.
pub struct GoogleHosts {
    pub accounts: String,
    pub oauth: String,
    pub gmail: String,
    pub www: String,
    pub docs: String,
    pub sheets: String,
    pub slides: String,
}

impl Default for GoogleHosts {
    fn default() -> Self {
        let host = |name: &str| format!("https://{name}.googleapis.com");
        Self {
            accounts: "https://accounts.google.com".to_owned(),
            oauth: host("oauth2"),
            gmail: host("gmail"),
            www: host("www"),
            docs: host("docs"),
            sheets: host("sheets"),
            slides: host("slides"),
        }
    }
}

pub struct GoogleClient {
    config: GoogleConfig,
    accounts: Api,
    oauth: Api,
    gmail: Api,
    www: Api,
    docs: Api,
    sheets: Api,
    slides: Api,
}

impl GoogleClient {
    pub fn new(config: GoogleConfig, hosts: &GoogleHosts, http: &Client) -> AppResult<Self> {
        let api = |base_url: &str| Api::new(http.clone(), base_url);
        Ok(Self {
            config,
            accounts: api(&hosts.accounts)?,
            oauth: api(&hosts.oauth)?,
            gmail: api(&hosts.gmail)?,
            www: api(&hosts.www)?,
            docs: api(&hosts.docs)?,
            sheets: api(&hosts.sheets)?,
            slides: api(&hosts.slides)?,
        })
    }

    async fn request_tokens(&self, grant: &[(&str, &str)]) -> AppResult<GoogleTokens> {
        let mut form = grant.to_vec();
        form.push(("client_id", &self.config.client_id));
        form.push(("client_secret", &self.config.client_secret));
        let request = self.oauth.http.post(self.oauth.url("token", &[]));
        let answer = send_json(request.form(&form)).await?;
        let lifetime = answer.get("expires_in").and_then(Value::as_i64);
        let lifetime = TimeDelta::try_seconds(lifetime.unwrap_or(DEFAULT_LIFETIME));
        let scopes = text(&answer, "scope");
        Ok(GoogleTokens {
            access_token: filled_text(&answer, "access_token").context("Google sent no token")?,
            refresh_token: text(&answer, "refresh_token"),
            expires_at: Utc::now() + lifetime.unwrap_or_default(),
            scopes: scopes.split_whitespace().map(str::to_owned).collect(),
            email: text(&answer, "email"),
        })
    }
}

async fn get(api: &Api, token: &str, url: Url, query: &[(&str, &str)]) -> AppResult<Value> {
    send_json(api.http.get(url).query(query).bearer_auth(token)).await
}

async fn post(api: &Api, token: &str, url: Url, body: &Value) -> AppResult<Value> {
    send_json(api.http.post(url).bearer_auth(token).json(body)).await
}

#[async_trait]
impl GoogleWorkspace for GoogleClient {
    fn consent_url(&self, state: &str, scopes: &[&str]) -> String {
        let mut url = self.accounts.url("o/oauth2/v2/auth", &[]);
        url.query_pairs_mut()
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &self.config.redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", &scopes.join(" "))
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("include_granted_scopes", "true")
            .append_pair("state", state);
        url.into()
    }

    async fn exchange_code(&self, code: &str) -> AppResult<GoogleTokens> {
        let grant = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &self.config.redirect_uri),
        ];
        self.request_tokens(&grant).await
    }

    async fn refresh(&self, refresh_token: &str) -> AppResult<GoogleTokens> {
        let grant = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        let mut tokens = self.request_tokens(&grant).await?;
        // Google usually sends no new one, which means that the old one stays.
        if tokens.refresh_token.is_empty() {
            tokens.refresh_token = refresh_token.to_owned();
        }
        Ok(tokens)
    }

    /// Succeeds in any case: the connection is removed here even when Google
    /// cannot be reached.
    async fn revoke(&self, token: &str) -> AppResult<()> {
        let request = self.oauth.http.post(self.oauth.url("revoke", &[]));
        if let Err(error) = send(request.form(&[("token", token)])).await {
            tracing::warn!(%error, "cannot revoke a Google token");
        }
        Ok(())
    }

    async fn gmail_search(&self, token: &str, query: &str) -> AppResult<Vec<GmailMessage>> {
        let url = self.gmail.url("gmail/v1/users/me/messages", &[]);
        let limit = MAX_RESULTS.to_string();
        let query = [("q", query), ("maxResults", &limit)];
        let found = get(&self.gmail, token, url, &query).await?;
        let ids = objects(&found, "messages").filter_map(|message| filled_text(message, "id"));
        let mut messages = Vec::new();
        for id in ids.take(MAX_RESULTS) {
            messages.push(self.gmail_read(token, &id).await?);
        }
        Ok(messages)
    }

    async fn gmail_read(&self, token: &str, message_id: &str) -> AppResult<GmailMessage> {
        let url = self
            .gmail
            .url("gmail/v1/users/me/messages/{}", &[message_id]);
        let message = get(&self.gmail, token, url, &[("format", "full")]).await?;
        Ok(read::gmail_message(&message, message_id))
    }

    async fn calendar_list(
        &self,
        token: &str,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<CalendarEvent>> {
        let url = self.www.url("calendar/v3/calendars/primary/events", &[]);
        let query = [
            ("timeMin", time_min),
            ("timeMax", time_max),
            ("singleEvents", "true"),
            ("orderBy", "startTime"),
        ];
        let answer = get(&self.www, token, url, &query).await?;
        let events = objects(&answer, "items").map(read::calendar_event);
        Ok(events.collect())
    }

    async fn calendar_free_busy(
        &self,
        token: &str,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<BusyPeriod>> {
        let url = self.www.url("calendar/v3/freeBusy", &[]);
        let body = json!({
            "timeMin": time_min,
            "timeMax": time_max,
            "items": [{"id": "primary"}],
        });
        let answer = post(&self.www, token, url, &body).await?;
        let periods = objects(&answer["calendars"]["primary"], "busy");
        let periods = periods.map(|period| BusyPeriod {
            start: text(period, "start"),
            end: text(period, "end"),
        });
        Ok(periods.collect())
    }

    async fn calendar_create_event(
        &self,
        token: &str,
        event: &NewCalendarEvent,
    ) -> AppResult<String> {
        let url = self.www.url("calendar/v3/calendars/primary/events", &[]);
        let attendees = event.attendees.iter().map(|email| json!({"email": email}));
        let body = json!({
            "summary": event.summary,
            "start": {"dateTime": event.start},
            "end": {"dateTime": event.end},
            "attendees": attendees.collect::<Vec<_>>(),
        });
        let created = post(&self.www, token, url, &body).await?;
        Ok(text(&created, "id"))
    }

    async fn drive_search(&self, token: &str, query: &str) -> AppResult<Vec<DriveFile>> {
        // Quotes would end the text within Google's query language.
        let query = query.replace('\\', r"\\").replace('\'', r"\'");
        let query = format!("name contains '{query}'");
        let limit = MAX_RESULTS.to_string();
        let query = [
            ("q", query.as_str()),
            ("pageSize", &limit),
            ("fields", "files(id,name,mimeType,webViewLink)"),
        ];
        let answer = get(
            &self.www,
            token,
            self.www.url("drive/v3/files", &[]),
            &query,
        )
        .await?;
        let files = objects(&answer, "files").map(|file| DriveFile {
            id: text(file, "id"),
            name: text(file, "name"),
            mime_type: text(file, "mimeType"),
            web_link: text(file, "webViewLink"),
        });
        Ok(files.collect())
    }

    async fn import_doc(&self, token: &str, doc_id: &str) -> AppResult<Vec<Value>> {
        let url = self.docs.url("v1/documents/{}", &[doc_id]);
        let document = get(&self.docs, token, url, &[]).await?;
        Ok(map_doc_elements(&read::doc_elements(&document)))
    }

    async fn sheets_read(&self, token: &str, spreadsheet: &str, range: &str) -> AppResult<String> {
        let range = if range.is_empty() {
            DEFAULT_RANGE
        } else {
            range
        };
        let path = "v4/spreadsheets/{}/values/{}";
        let url = self.sheets.url(path, &[spreadsheet, range]);
        let answer = get(&self.sheets, token, url, &[]).await?;
        let rows: Vec<_> = list(&answer, "values")
            .iter()
            .map(read::sheet_row)
            .collect();
        Ok(rows.join("\n"))
    }

    async fn slides_read(&self, token: &str, presentation: &str) -> AppResult<String> {
        let url = self.slides.url("v1/presentations/{}", &[presentation]);
        let presentation = get(&self.slides, token, url, &[]).await?;
        Ok(read::slides_text(&presentation))
    }
}
