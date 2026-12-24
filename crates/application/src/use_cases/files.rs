//! Image uploads (file-uploads spec). The type comes from the content, not from
//! what the client declares, and only raster images are accepted: a script or SVG
//! must never be served as an image.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::repositories::DocumentRepository;
use crate::ports::storage::{Blob, BlobStorage};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::realtime::RealtimeUseCases;
use chrono::{DateTime, TimeDelta, Utc};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const REFERENCE_KNOWN_FOR: TimeDelta = TimeDelta::seconds(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedFile {
    pub id: String,
    pub url: String,
    pub content_type: &'static str,
}

fn image_type(content: &[u8]) -> Option<&'static str> {
    match content {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

fn file_key(workspace: &WorkspaceId, file: &str) -> String {
    format!("files/{workspace}/{file}")
}

/// Whether a text anywhere in `value` has the address of the file.
fn refers_to(value: &Value, address: &str) -> bool {
    match value {
        Value::String(text) => text.match_indices(address).any(|(at, _)| {
            let after = text[at + address.len()..].chars().next();
            !after.is_some_and(|next| next.is_ascii_alphanumeric() || "-_".contains(next))
        }),
        Value::Array(values) => values.iter().any(|value| refers_to(value, address)),
        Value::Object(fields) => fields.values().any(|value| refers_to(value, address)),
        _ => false,
    }
}

fn file_address(workspace: &WorkspaceId, file: &str) -> String {
    format!("/api/v1/workspaces/{workspace}/files/{file}")
}

/// Files that documents referred to lately, so that a page with many images does not
/// read the whole document for each. A missing reference is not kept, because the
/// block of a new image may be stored a moment later.
#[derive(Default)]
pub struct FileReferences(Mutex<HashMap<(DocumentId, String), DateTime<Utc>>>);

impl FileReferences {
    fn has(&self, document: &DocumentId, file: &str, now: DateTime<Utc>) -> bool {
        let known = self.0.lock();
        let seen_at = known.get(&(document.clone(), file.to_owned()));
        seen_at.is_some_and(|seen_at| now - *seen_at < REFERENCE_KNOWN_FOR)
    }

    fn note(&self, document: &DocumentId, file: &str, now: DateTime<Utc>) {
        let mut known = self.0.lock();
        known.retain(|_, seen_at| now - *seen_at < REFERENCE_KNOWN_FOR);
        known.insert((document.clone(), file.to_owned()), now);
    }
}

pub struct FileUseCases {
    pub blobs: Arc<dyn BlobStorage>,
    pub documents: Arc<dyn DocumentRepository>,
    pub realtime: Arc<RealtimeUseCases>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub references: FileReferences,
}

impl FileUseCases {
    pub async fn upload_image(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        content: Vec<u8>,
    ) -> AppResult<UploadedFile> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        self.store(workspace, content).await
    }

    /// Stores an image for a document, in its workspace. Who may write on the
    /// document needs no workspace role.
    pub async fn upload_to_document(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        content: Vec<u8>,
    ) -> AppResult<UploadedFile> {
        let document = self.document(caller, document, Role::Editor).await?;
        self.store(&document.workspace_id, content).await
    }

    async fn store(&self, workspace: &WorkspaceId, content: Vec<u8>) -> AppResult<UploadedFile> {
        if content.is_empty() {
            return Err(AppError::validation("empty file"));
        }
        if content.len() > MAX_IMAGE_BYTES {
            return Err(AppError::validation("file too large (max 10 MB)"));
        }
        let content_type = image_type(&content).ok_or_else(|| {
            AppError::validation("unsupported image type (allowed: png, jpeg, gif, webp)")
        })?;
        let id = self.ids.new_id();
        let key = file_key(workspace, &id);
        self.blobs
            .put(Blob {
                key,
                content,
                content_type: content_type.to_owned(),
            })
            .await?;
        let url = file_address(workspace, &id);
        Ok(UploadedFile {
            id,
            url,
            content_type,
        })
    }

    pub async fn get_file(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        file: &str,
    ) -> AppResult<Option<Blob>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.blobs.get(&file_key(workspace, file)).await
    }

    /// A file that the content of the document refers to, for everyone who may read
    /// the document.
    pub async fn get_file_of_document(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        file: &str,
    ) -> AppResult<Option<Blob>> {
        let document = self.document(caller, document, Role::Viewer).await?;
        let (id, workspace) = (&document.id, &document.workspace_id);
        let now = self.clock.now();
        if !self.references.has(id, file, now) {
            let address = file_address(workspace, file);
            let blocks = self.realtime.stored_blocks(id).await?;
            if !blocks.iter().any(|block| refers_to(block, &address)) {
                return Ok(None);
            }
            self.references.note(id, file, now);
        }
        self.blobs.get(&file_key(workspace, file)).await
    }

    async fn document(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        role: Role,
    ) -> AppResult<Document> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        let document = document.filter(|document| !document.trashed);
        let document = document.ok_or_else(|| AppError::not_found("document not found"))?;
        self.access
            .require_document(caller, &document, role)
            .await?;
        Ok(document)
    }
}
