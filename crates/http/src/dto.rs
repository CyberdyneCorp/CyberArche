//! What the responses of several routes share.

use chrono::{DateTime, SecondsFormat, Utc};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use serde::{Serialize, Serializer};

/// A response with the named fields of a domain type, so that new fields of the
/// domain are not published by accident.
macro_rules! response {
    ($(#[$doc:meta])* $name:ident from $domain:ty { $($(#[$attribute:meta])* $field:ident: $kind:ty),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, serde::Serialize)]
        pub struct $name {
            $($(#[$attribute])* pub $field: $kind),+
        }

        impl From<$domain> for $name {
            fn from(value: $domain) -> Self {
                Self { $($field: value.$field.into()),+ }
            }
        }
    };
}
pub(crate) use response;

/// A time as clients expect it: in UTC, with either six digits or none after the
/// second.
#[derive(Debug, Clone, Copy)]
pub struct Time(DateTime<Utc>);

impl From<DateTime<Utc>> for Time {
    fn from(time: DateTime<Utc>) -> Self {
        Self(time)
    }
}

impl Serialize for Time {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let precision = match self.0.timestamp_subsec_micros() {
            0 => SecondsFormat::Secs,
            _ => SecondsFormat::Micros,
        };
        serializer.serialize_str(&self.0.to_rfc3339_opts(precision, true))
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(transparent)]
pub struct OptionalTime(Option<Time>);

impl From<Option<DateTime<Utc>>> for OptionalTime {
    fn from(time: Option<DateTime<Utc>>) -> Self {
        Self(time.map(Time))
    }
}

#[derive(Debug, Serialize)]
pub struct DocumentResponse {
    id: DocumentId,
    workspace_id: WorkspaceId,
    title: String,
    parent_id: Option<DocumentId>,
    position: i32,
    created_by: UserId,
    created_at: Time,
    updated_at: Time,
    trashed: bool,
    teamspace_id: Option<TeamspaceId>,
    folder_id: Option<FolderId>,
    /// Whose private document it is; null in a teamspace.
    owner_id: Option<UserId>,
}

impl From<Document> for DocumentResponse {
    fn from(document: Document) -> Self {
        Self {
            owner_id: document.private_owner().cloned(),
            id: document.id,
            workspace_id: document.workspace_id,
            title: document.title,
            parent_id: document.parent_id,
            position: document.position,
            created_by: document.created_by,
            created_at: document.created_at.into(),
            updated_at: document.updated_at.into(),
            trashed: document.trashed,
            teamspace_id: document.teamspace_id,
            folder_id: document.folder_id,
        }
    }
}

/// A document with the caller's own role on it.
#[derive(Debug, Serialize)]
pub struct DocumentWithRoleResponse {
    #[serde(flatten)]
    document: DocumentResponse,
    role: Role,
}

impl From<(Document, Role)> for DocumentWithRoleResponse {
    fn from((document, role): (Document, Role)) -> Self {
        Self {
            document: document.into(),
            role,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn times_have_six_digits_or_none() {
        for (text, expected) in [
            ("2026-01-02T03:04:05Z", "2026-01-02T03:04:05Z"),
            ("2026-01-02T03:04:05.120Z", "2026-01-02T03:04:05.120000Z"),
            ("2026-01-02T03:04:05.000001Z", "2026-01-02T03:04:05.000001Z"),
        ] {
            let time = Time(text.parse().unwrap());
            assert_eq!(json!(time), json!(expected));
        }
    }
}
