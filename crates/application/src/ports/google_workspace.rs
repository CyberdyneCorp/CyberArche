//! Google's OAuth flow and APIs, and stored connections
//! (google-workspace-connector spec).

use crate::error::AppResult;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::google_workspace::{
    BusyPeriod, CalendarEvent, DriveFile, GmailMessage, GoogleConnection,
};
use cyberarche_domain::ids::{TenantId, UserId, WorkspaceId};
use serde_json::Value;

/// Plaintext tokens; held only while handling a request.
#[derive(Clone, PartialEq, Eq)]
pub struct GoogleTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    pub scopes: Vec<String>,
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCalendarEvent {
    pub summary: String,
    pub start: String,
    pub end: String,
    pub attendees: Vec<String>,
}

/// Gmail, Drive, Docs, Sheets and Slides are read-only; Calendar can be written.
#[async_trait]
pub trait GoogleWorkspace: Send + Sync {
    /// The consent page asking for exactly `scopes`.
    fn consent_url(&self, state: &str, scopes: &[&str]) -> String;
    async fn exchange_code(&self, code: &str) -> AppResult<GoogleTokens>;
    /// Fails when the refresh token has been revoked.
    async fn refresh(&self, refresh_token: &str) -> AppResult<GoogleTokens>;
    async fn revoke(&self, token: &str) -> AppResult<()>;

    async fn gmail_search(&self, token: &str, query: &str) -> AppResult<Vec<GmailMessage>>;
    async fn gmail_read(&self, token: &str, message_id: &str) -> AppResult<GmailMessage>;

    async fn calendar_list(
        &self,
        token: &str,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<CalendarEvent>>;
    async fn calendar_free_busy(
        &self,
        token: &str,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<BusyPeriod>>;
    /// Returns the id of the new event.
    async fn calendar_create_event(
        &self,
        token: &str,
        event: &NewCalendarEvent,
    ) -> AppResult<String>;

    async fn drive_search(&self, token: &str, query: &str) -> AppResult<Vec<DriveFile>>;
    /// The document as editor blocks.
    async fn import_doc(&self, token: &str, doc_id: &str) -> AppResult<Vec<Value>>;
    /// Cell values as text. An empty range means the whole sheet.
    async fn sheets_read(&self, token: &str, spreadsheet: &str, range: &str) -> AppResult<String>;
    async fn slides_read(&self, token: &str, presentation: &str) -> AppResult<String>;
}

/// A connection belongs to one user in one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConnectionOwner {
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub user_id: UserId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedTokens {
    pub access: Vec<u8>,
    pub refresh: Vec<u8>,
}

#[async_trait]
pub trait GoogleConnectionRepository: Send + Sync {
    /// Adds or replaces the owner's connection and tokens.
    async fn upsert(
        &self,
        connection: &GoogleConnection,
        tokens: &EncryptedTokens,
    ) -> AppResult<()>;
    async fn get(&self, owner: &ConnectionOwner) -> AppResult<Option<GoogleConnection>>;
    async fn read_tokens(&self, owner: &ConnectionOwner) -> AppResult<Option<EncryptedTokens>>;
    async fn set_status(
        &self,
        owner: &ConnectionOwner,
        status: &str,
        updated_at: DateTime<Utc>,
    ) -> AppResult<()>;
    async fn delete(&self, owner: &ConnectionOwner) -> AppResult<()>;
}
