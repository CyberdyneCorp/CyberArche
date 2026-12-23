//! Image uploads (file-uploads spec). The type comes from the content, not from
//! what the client declares, and only raster images are accepted: a script or SVG
//! must never be served as an image.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::storage::{Blob, BlobStorage};
use crate::ports::telemetry::IdGenerator;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use std::sync::Arc;

pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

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

pub struct FileUseCases {
    pub blobs: Arc<dyn BlobStorage>,
    pub access: AccessControl,
    pub ids: Arc<dyn IdGenerator>,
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
        let url = format!("/api/v1/workspaces/{workspace}/files/{id}");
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
}
