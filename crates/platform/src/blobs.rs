use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::storage::{Blob, BlobStorage};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use tokio::fs;

const DEFAULT_CONTENT_TYPE: &str = "application/octet-stream";

#[derive(Serialize, Deserialize)]
struct Meta {
    #[serde(default)]
    key: String,
    content_type: Option<String>,
}

/// Blobs below one directory, in files named by the hash of their key.
#[derive(Debug, Clone)]
pub struct FileBlobs(PathBuf);

impl FileBlobs {
    pub fn new(root: impl Into<PathBuf>) -> AppResult<Self> {
        let root = root.into();
        let created = std::fs::create_dir_all(&root);
        created.with_context(|| format!("cannot create {}", root.display()))?;
        Ok(Self(root))
    }

    /// The files with the content and the metadata of a blob.
    fn paths(&self, key: &str) -> (PathBuf, PathBuf) {
        let digest = hex::encode(Sha256::digest(key));
        let directory = self.0.join(&digest[..2]);
        let file = |extension| directory.join(format!("{digest}.{extension}"));
        (file("bin"), file("meta.json"))
    }
}

/// `None` when there is no such file.
fn existing<T>(result: std::io::Result<T>) -> anyhow::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("cannot access a stored file"),
    }
}

async fn read_content_type(path: &Path) -> anyhow::Result<Option<String>> {
    let Some(meta) = existing(fs::read(path).await)? else {
        return Ok(None);
    };
    let meta: Meta = serde_json::from_slice(&meta).context("unreadable blob metadata")?;
    Ok(meta.content_type)
}

#[async_trait]
impl BlobStorage for FileBlobs {
    async fn put(&self, blob: Blob) -> AppResult<()> {
        let (content, meta) = self.paths(&blob.key);
        let stored = Meta {
            key: blob.key,
            content_type: Some(blob.content_type),
        };
        let stored = serde_json::to_vec(&stored).context("blob metadata")?;
        if let Some(directory) = content.parent() {
            let created = fs::create_dir_all(directory).await;
            created.context("cannot create a blob directory")?;
        }
        let written = fs::write(&content, &blob.content).await;
        written.context("cannot store a file")?;
        let written = fs::write(&meta, stored).await;
        written.context("cannot store the metadata of a file")?;
        Ok(())
    }

    async fn get(&self, key: &str) -> AppResult<Option<Blob>> {
        let (content, meta) = self.paths(key);
        let Some(content) = existing(fs::read(&content).await)? else {
            return Ok(None);
        };
        let content_type = read_content_type(&meta).await?;
        Ok(Some(Blob {
            key: key.to_owned(),
            content,
            content_type: content_type.unwrap_or_else(|| DEFAULT_CONTENT_TYPE.to_owned()),
        }))
    }

    async fn delete(&self, key: &str) -> AppResult<()> {
        let (content, meta) = self.paths(key);
        existing(fs::remove_file(content).await)?;
        existing(fs::remove_file(meta).await)?;
        Ok(())
    }
}
