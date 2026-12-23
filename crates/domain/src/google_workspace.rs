//! Google Workspace connector (google-workspace-connector spec). The connection
//! holds metadata only; OAuth tokens stay encrypted in the repository.

use crate::ids::{GoogleConnectionId, TenantId, UserId, WorkspaceId};
use crate::pyvalue::py_str;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

macro_rules! scope {
    ($name:literal) => {
        concat!("https://www.googleapis.com/auth/", $name)
    };
}

pub const SCOPE_GMAIL_READ: &str = scope!("gmail.readonly");
/// List, create and update events: the only writable surface.
pub const SCOPE_CALENDAR_EVENTS: &str = scope!("calendar.events");
pub const SCOPE_CALENDAR_FREEBUSY: &str = scope!("calendar.freebusy");
pub const SCOPE_DRIVE: &str = scope!("drive.readonly");
pub const SCOPE_DOCS: &str = scope!("documents.readonly");
pub const SCOPE_SHEETS: &str = scope!("spreadsheets.readonly");
pub const SCOPE_SLIDES: &str = scope!("presentations.readonly");

pub const STATUS_CONNECTED: &str = "connected";
pub const STATUS_NEEDS_RECONNECT: &str = "needs_reconnect";
pub const STATUS_DISCONNECTED: &str = "disconnected";

/// The scopes behind each tool group a user can consent to.
pub const SCOPE_GROUPS: [(&str, &[&str]); 5] = [
    ("gmail_read", &[SCOPE_GMAIL_READ]),
    (
        "calendar",
        &[SCOPE_CALENDAR_EVENTS, SCOPE_CALENDAR_FREEBUSY],
    ),
    ("drive", &[SCOPE_DRIVE, SCOPE_DOCS]),
    ("sheets", &[SCOPE_SHEETS]),
    ("slides", &[SCOPE_SLIDES]),
];

/// Scopes for the consented groups, without repeats. Unknown groups add none.
pub fn scopes_for_groups<S: AsRef<str>>(groups: &[S]) -> Vec<&'static str> {
    let mut scopes = Vec::new();
    for group in groups {
        let known = SCOPE_GROUPS
            .iter()
            .find(|(name, _)| *name == group.as_ref());
        for scope in known.map_or(&[][..], |(_, scopes)| scopes) {
            if !scopes.contains(scope) {
                scopes.push(*scope);
            }
        }
    }
    scopes
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleConnection {
    pub id: GoogleConnectionId,
    pub tenant_id: TenantId,
    pub workspace_id: WorkspaceId,
    pub user_id: UserId,
    pub google_email: String,
    pub status: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub token_expires_at: Option<DateTime<Utc>>,
}

impl GoogleConnection {
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|own| own == scope)
    }

    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.token_expires_at.is_some_and(|expiry| now >= expiry)
    }

    pub fn is_usable(&self) -> bool {
        self.status == STATUS_CONNECTED
    }
}

/// Maps a Google Doc's simplified elements (`{type, text, level?}`) to blocks.
/// Unknown types become paragraphs, so no content is lost.
pub fn map_doc_elements(elements: &[Value]) -> Vec<Value> {
    elements.iter().map(map_doc_element).collect()
}

fn map_doc_element(element: &Value) -> Value {
    let kind = element
        .get("type")
        .map_or_else(|| "paragraph".to_owned(), py_str);
    let text = element.get("text").map(py_str).unwrap_or_default();
    match kind.as_str() {
        "heading" => {
            let level = element
                .get("level")
                .and_then(Value::as_i64)
                .unwrap_or(2)
                .clamp(1, 4);
            json!({"type": "heading", "data": {"text": text, "level": level}})
        }
        "code" => json!({"type": "code", "data": {"source": text, "language": "text"}}),
        "bulleted_list" | "numbered_list" | "quote" => {
            json!({"type": kind, "data": {"text": text}})
        }
        _ => json!({"type": "paragraph", "data": {"text": text}}),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GmailMessage {
    pub id: String,
    pub thread_id: String,
    pub subject: String,
    pub sender: String,
    pub snippet: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub id: String,
    pub summary: String,
    pub start: String,
    pub end: String,
    pub attendees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyPeriod {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub web_link: String,
}
