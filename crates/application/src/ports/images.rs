//! Text-to-image generation (ai-agent spec).

use crate::error::AppResult;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedImage {
    pub content: Vec<u8>,
    pub content_type: String,
}

#[async_trait]
pub trait ImageGeneration: Send + Sync {
    /// `size` is for example "1024x1024".
    async fn generate(&self, prompt: &str, size: &str) -> AppResult<GeneratedImage>;
}
