use super::table::Table;
use crate::error::AppResult;
use crate::ports::google_workspace::{
    ConnectionOwner, EncryptedTokens, GoogleConnectionRepository, GoogleTokens, GoogleWorkspace,
    NewCalendarEvent,
};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use cyberarche_domain::google_workspace::{
    BusyPeriod, CalendarEvent, DriveFile, GmailMessage, GoogleConnection,
};
use parking_lot::Mutex;
use serde_json::{Value, json};

#[derive(Debug, Default)]
pub struct MemoryGoogleConnections(Table<ConnectionOwner, (GoogleConnection, EncryptedTokens)>);

#[async_trait]
impl GoogleConnectionRepository for MemoryGoogleConnections {
    async fn upsert(
        &self,
        connection: &GoogleConnection,
        tokens: &EncryptedTokens,
    ) -> AppResult<()> {
        let owner = ConnectionOwner {
            tenant_id: connection.tenant_id.clone(),
            workspace_id: connection.workspace_id.clone(),
            user_id: connection.user_id.clone(),
        };
        self.0.put(owner, (connection.clone(), tokens.clone()));
        Ok(())
    }

    async fn get(&self, owner: &ConnectionOwner) -> AppResult<Option<GoogleConnection>> {
        Ok(self.0.get(owner).map(|(connection, _)| connection))
    }

    async fn read_tokens(&self, owner: &ConnectionOwner) -> AppResult<Option<EncryptedTokens>> {
        Ok(self.0.get(owner).map(|(_, tokens)| tokens))
    }

    async fn set_status(
        &self,
        owner: &ConnectionOwner,
        status: &str,
        updated_at: DateTime<Utc>,
    ) -> AppResult<()> {
        if let Some((mut connection, tokens)) = self.0.get(owner) {
            connection.status = status.to_owned();
            connection.updated_at = updated_at;
            self.0.put(owner.clone(), (connection, tokens));
        }
        Ok(())
    }

    async fn delete(&self, owner: &ConnectionOwner) -> AppResult<()> {
        self.0.remove(owner);
        Ok(())
    }
}

#[derive(Debug, Default)]
struct GoogleState {
    scopes: Vec<String>,
    refresh_fails: bool,
    empty: bool,
    tokens_used: Vec<String>,
    revoked: Vec<String>,
    events: Vec<NewCalendarEvent>,
}

/// Grants the scopes last asked for, returns prepared data, and records the
/// access tokens it was called with. Access tokens last one hour.
#[derive(Debug, Default)]
pub struct ScriptedGoogle(Mutex<GoogleState>);

impl ScriptedGoogle {
    pub fn fail_refresh(&self) {
        self.0.lock().refresh_fails = true;
    }

    /// Makes searches and documents come back empty.
    pub fn set_empty(&self) {
        self.0.lock().empty = true;
    }

    pub fn tokens_used(&self) -> Vec<String> {
        self.0.lock().tokens_used.clone()
    }

    pub fn revoked(&self) -> Vec<String> {
        self.0.lock().revoked.clone()
    }

    pub fn events(&self) -> Vec<NewCalendarEvent> {
        self.0.lock().events.clone()
    }

    /// Records the token, and returns `data` unless results are to be empty.
    fn using<T: Default>(&self, token: &str, data: T) -> AppResult<T> {
        let mut state = self.0.lock();
        state.tokens_used.push(token.to_owned());
        Ok(if state.empty { T::default() } else { data })
    }

    fn tokens(&self, access: &str, refresh: &str) -> GoogleTokens {
        GoogleTokens {
            access_token: access.to_owned(),
            refresh_token: refresh.to_owned(),
            expires_at: super::telemetry::start() + Duration::hours(1),
            scopes: self.0.lock().scopes.clone(),
            email: "user@example.com".to_owned(),
        }
    }
}

fn message(id: &str, subject: &str) -> GmailMessage {
    GmailMessage {
        id: id.to_owned(),
        thread_id: "t1".to_owned(),
        subject: subject.to_owned(),
        sender: "a@b.com".to_owned(),
        snippet: "hello".to_owned(),
        body: "full body".to_owned(),
    }
}

#[async_trait]
impl GoogleWorkspace for ScriptedGoogle {
    fn consent_url(&self, state: &str, scopes: &[&str]) -> String {
        self.0.lock().scopes = scopes.iter().map(|scope| (*scope).to_owned()).collect();
        let scopes = scopes.join("%20");
        format!("https://accounts.google.com/o/oauth2/v2/auth?state={state}&scope={scopes}")
    }

    async fn exchange_code(&self, code: &str) -> AppResult<GoogleTokens> {
        Ok(self.tokens(&format!("access-{code}"), &format!("refresh-{code}")))
    }

    async fn refresh(&self, refresh_token: &str) -> AppResult<GoogleTokens> {
        if self.0.lock().refresh_fails {
            return Err(anyhow::anyhow!("refresh token revoked").into());
        }
        Ok(self.tokens("access-refreshed", refresh_token))
    }

    async fn revoke(&self, token: &str) -> AppResult<()> {
        self.0.lock().revoked.push(token.to_owned());
        Ok(())
    }

    async fn gmail_search(&self, token: &str, query: &str) -> AppResult<Vec<GmailMessage>> {
        self.using(token, vec![message("m1", &format!("re: {query}"))])
    }

    async fn gmail_read(&self, token: &str, message_id: &str) -> AppResult<GmailMessage> {
        self.using(token, ())?;
        Ok(message(message_id, "Subject"))
    }

    async fn calendar_list(
        &self,
        token: &str,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<CalendarEvent>> {
        self.using(
            token,
            vec![CalendarEvent {
                id: "e1".to_owned(),
                summary: "Standup".to_owned(),
                start: time_min.to_owned(),
                end: time_max.to_owned(),
                attendees: Vec::new(),
            }],
        )
    }

    async fn calendar_free_busy(
        &self,
        token: &str,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<BusyPeriod>> {
        self.using(
            token,
            vec![BusyPeriod {
                start: time_min.to_owned(),
                end: time_max.to_owned(),
            }],
        )
    }

    async fn calendar_create_event(
        &self,
        token: &str,
        event: &NewCalendarEvent,
    ) -> AppResult<String> {
        self.using(token, ())?;
        self.0.lock().events.push(event.clone());
        Ok("event-1".to_owned())
    }

    async fn drive_search(&self, token: &str, query: &str) -> AppResult<Vec<DriveFile>> {
        self.using(
            token,
            vec![DriveFile {
                id: "d1".to_owned(),
                name: format!("{query}.doc"),
                mime_type: "application/vnd.google-apps.document".to_owned(),
                web_link: String::new(),
            }],
        )
    }

    async fn import_doc(&self, token: &str, doc_id: &str) -> AppResult<Vec<Value>> {
        self.using(
            token,
            vec![
                json!({"type": "heading", "data": {"text": "Imported", "level": 2}}),
                json!({"type": "paragraph", "data": {"text": format!("from doc {doc_id}")}}),
            ],
        )
    }

    async fn sheets_read(&self, token: &str, spreadsheet: &str, _range: &str) -> AppResult<String> {
        self.using(token, format!("A1\tB1\nvalues from {spreadsheet}"))
    }

    async fn slides_read(&self, token: &str, presentation: &str) -> AppResult<String> {
        self.using(token, format!("Slide 1: deck {presentation}"))
    }
}
