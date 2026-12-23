//! Google Workspace, connected per user (google-workspace-connector spec).
//!
//! Every call uses the caller's own connection, needs the matching scope, and
//! refreshes an expired access token first.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::google_workspace::{
    ConnectionOwner, EncryptedTokens, GoogleConnectionRepository, GoogleTokens, GoogleWorkspace,
    NewCalendarEvent,
};
use crate::ports::mcp::SecretBox;
use crate::ports::telemetry::{Clock, IdGenerator};
use base64::{Engine, engine::general_purpose::URL_SAFE};
use cyberarche_domain::google_workspace::{
    BusyPeriod, CalendarEvent, DriveFile, GmailMessage, GoogleConnection, SCOPE_CALENDAR_EVENTS,
    SCOPE_CALENDAR_FREEBUSY, SCOPE_DOCS, SCOPE_DRIVE, SCOPE_GMAIL_READ, SCOPE_SHEETS, SCOPE_SLIDES,
    STATUS_CONNECTED, STATUS_NEEDS_RECONNECT, scopes_for_groups,
};
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use serde_json::{Value, json};
use std::sync::Arc;

pub struct GoogleWorkspaceUseCases {
    pub connections: Arc<dyn GoogleConnectionRepository>,
    pub google: Arc<dyn GoogleWorkspace>,
    pub secrets: Arc<dyn SecretBox>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl GoogleWorkspaceUseCases {
    /// The consent page for the scopes of the chosen tool groups.
    pub async fn connect(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        groups: &[String],
    ) -> AppResult<String> {
        let owner = self.owner(caller, workspace).await?;
        let scopes = scopes_for_groups(groups);
        if scopes.is_empty() {
            return Err(AppError::validation(
                "choose at least one Google tool group",
            ));
        }
        Ok(self.google.consent_url(&self.sign_state(&owner), &scopes))
    }

    /// Handles Google's callback. The state tells whose connection this is.
    pub async fn complete_connect(&self, state: &str, code: &str) -> AppResult<GoogleConnection> {
        let owner = self
            .verify_state(state)
            .ok_or_else(|| AppError::validation("invalid OAuth state"))?;
        let tokens = self.google.exchange_code(code).await?;
        let now = self.clock.now();
        let connection = GoogleConnection {
            id: self.ids.new_id().into(),
            tenant_id: owner.tenant_id,
            workspace_id: owner.workspace_id,
            user_id: owner.user_id,
            google_email: tokens.email.clone(),
            status: STATUS_CONNECTED.to_owned(),
            scopes: tokens.scopes.clone(),
            created_at: now,
            updated_at: now,
            token_expires_at: Some(tokens.expires_at),
        };
        self.store(&connection, &tokens).await?;
        Ok(connection)
    }

    pub async fn status(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Option<GoogleConnection>> {
        let owner = self.owner(caller, workspace).await?;
        self.connections.get(&owner).await
    }

    /// Deletes the stored tokens after trying to revoke them at Google.
    pub async fn disconnect(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<()> {
        let owner = self.owner(caller, workspace).await?;
        if let Some(tokens) = self.connections.read_tokens(&owner).await?
            && let Err(error) = self.revoke(&tokens).await
        {
            tracing::warn!(%error, "could not revoke a Google token");
        }
        self.connections.delete(&owner).await
    }

    pub async fn gmail_search(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        query: &str,
    ) -> AppResult<Vec<GmailMessage>> {
        let token = self.token(caller, workspace, SCOPE_GMAIL_READ).await?;
        self.google.gmail_search(&token, query).await
    }

    pub async fn gmail_read(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        message_id: &str,
    ) -> AppResult<GmailMessage> {
        let token = self.token(caller, workspace, SCOPE_GMAIL_READ).await?;
        self.google.gmail_read(&token, message_id).await
    }

    pub async fn calendar_list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<CalendarEvent>> {
        let token = self.token(caller, workspace, SCOPE_CALENDAR_EVENTS).await?;
        self.google.calendar_list(&token, time_min, time_max).await
    }

    pub async fn calendar_free_busy(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        time_min: &str,
        time_max: &str,
    ) -> AppResult<Vec<BusyPeriod>> {
        let token = self
            .token(caller, workspace, SCOPE_CALENDAR_FREEBUSY)
            .await?;
        self.google
            .calendar_free_busy(&token, time_min, time_max)
            .await
    }

    /// The only write to Google.
    pub async fn calendar_create_event(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        event: &NewCalendarEvent,
    ) -> AppResult<String> {
        let token = self.token(caller, workspace, SCOPE_CALENDAR_EVENTS).await?;
        self.google.calendar_create_event(&token, event).await
    }

    pub async fn drive_search(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        query: &str,
    ) -> AppResult<Vec<DriveFile>> {
        let token = self.token(caller, workspace, SCOPE_DRIVE).await?;
        self.google.drive_search(&token, query).await
    }

    /// A Google Doc as blocks that name their source document.
    pub async fn import_doc(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        doc_id: &str,
    ) -> AppResult<Vec<Value>> {
        let token = self.token(caller, workspace, SCOPE_DOCS).await?;
        let mut blocks = self.google.import_doc(&token, doc_id).await?;
        for block in &mut blocks {
            if block["data"].is_null() {
                block["data"] = json!({});
            }
            if block["data"]["source_doc"].is_null() {
                block["data"]["source_doc"] = doc_id.into();
            }
        }
        Ok(blocks)
    }

    pub async fn sheets_read(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        spreadsheet: &str,
        range: &str,
    ) -> AppResult<String> {
        let token = self.token(caller, workspace, SCOPE_SHEETS).await?;
        self.google.sheets_read(&token, spreadsheet, range).await
    }

    pub async fn slides_read(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        presentation: &str,
    ) -> AppResult<String> {
        let token = self.token(caller, workspace, SCOPE_SLIDES).await?;
        self.google.slides_read(&token, presentation).await
    }

    async fn owner(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<ConnectionOwner> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        Ok(ConnectionOwner {
            tenant_id: caller.tenant_id.clone(),
            workspace_id: workspace.clone(),
            user_id: caller.user_id.clone(),
        })
    }

    /// A valid access token of the caller's own connection.
    async fn token(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        scope: &str,
    ) -> AppResult<String> {
        let not_connected =
            || AppError::validation("no connected Google account — connect Google in settings");
        let owner = self.owner(caller, workspace).await?;
        let connection = self
            .connections
            .get(&owner)
            .await?
            .filter(GoogleConnection::is_usable)
            .ok_or_else(not_connected)?;
        if !connection.has_scope(scope) {
            return Err(AppError::validation(
                "this Google permission was not granted — reconnect Google and enable the \
                 required tool group",
            ));
        }
        let tokens = self
            .connections
            .read_tokens(&owner)
            .await?
            .ok_or_else(not_connected)?;
        if connection.is_expired(self.clock.now()) {
            return self.refresh(&owner, connection, &tokens).await;
        }
        self.secrets.decrypt(&tokens.access)
    }

    async fn refresh(
        &self,
        owner: &ConnectionOwner,
        connection: GoogleConnection,
        tokens: &EncryptedTokens,
    ) -> AppResult<String> {
        let now = self.clock.now();
        let refresh_token = self.secrets.decrypt(&tokens.refresh)?;
        let fresh = match self.google.refresh(&refresh_token).await {
            Ok(fresh) => fresh,
            Err(error) => {
                tracing::warn!(%error, "Google token refresh failed");
                self.connections
                    .set_status(owner, STATUS_NEEDS_RECONNECT, now)
                    .await?;
                return Err(AppError::validation(
                    "Google session expired — please reconnect Google in settings",
                ));
            }
        };
        let connection = GoogleConnection {
            token_expires_at: Some(fresh.expires_at),
            updated_at: now,
            ..connection
        };
        self.store(&connection, &fresh).await?;
        Ok(fresh.access_token)
    }

    async fn store(&self, connection: &GoogleConnection, tokens: &GoogleTokens) -> AppResult<()> {
        let encrypted = EncryptedTokens {
            access: self.secrets.encrypt(&tokens.access_token),
            refresh: self.secrets.encrypt(&tokens.refresh_token),
        };
        self.connections.upsert(connection, &encrypted).await
    }

    async fn revoke(&self, tokens: &EncryptedTokens) -> AppResult<()> {
        let refresh_token = self.secrets.decrypt(&tokens.refresh)?;
        self.google.revoke(&refresh_token).await
    }

    /// Encryption also authenticates the state, so it cannot be forged.
    fn sign_state(&self, owner: &ConnectionOwner) -> String {
        let payload = json!({
            "t": owner.tenant_id.as_str(),
            "w": owner.workspace_id.as_str(),
            "u": owner.user_id.as_str(),
            "n": self.ids.new_id(),
        });
        URL_SAFE.encode(self.secrets.encrypt(&payload.to_string()))
    }

    fn verify_state(&self, state: &str) -> Option<ConnectionOwner> {
        let encrypted = URL_SAFE.decode(state).ok()?;
        let payload = self.secrets.decrypt(&encrypted).ok()?;
        let payload: Value = serde_json::from_str(&payload).ok()?;
        Some(ConnectionOwner {
            tenant_id: payload["t"].as_str()?.into(),
            workspace_id: payload["w"].as_str()?.into(),
            user_id: payload["u"].as_str()?.into(),
        })
    }
}
