use crate::error::AppResult;
use crate::ports::identity::{Claims, Directory, DirectoryPage, DirectoryUser, TokenVerifier};
use async_trait::async_trait;
use cyberarche_domain::DomainError;
use std::collections::HashMap;

/// Organization users by organization id.
#[derive(Debug, Default)]
pub struct MemoryDirectory(pub HashMap<String, Vec<DirectoryUser>>);

#[async_trait]
impl Directory for MemoryDirectory {
    async fn list_org_users(
        &self,
        org_id: &str,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> AppResult<DirectoryPage> {
        let needle = search.unwrap_or_default().to_lowercase();
        let matches = |user: &&DirectoryUser| {
            let email = user.email.as_deref().unwrap_or_default().to_lowercase();
            needle.is_empty() || email.contains(&needle)
        };
        let all = self.0.get(org_id).map(Vec::as_slice).unwrap_or_default();
        let found: Vec<DirectoryUser> = all.iter().filter(matches).cloned().collect();
        let total = found.len();
        let start = page.saturating_sub(1) * page_size;
        let users = found.into_iter().skip(start).take(page_size).collect();
        Ok(DirectoryPage {
            users,
            total,
            page,
            page_size,
        })
    }

    async fn find_member(&self, org_id: &str, user_id: &str) -> AppResult<Option<DirectoryUser>> {
        let mut users = self.0.get(org_id).into_iter().flatten();
        Ok(users.find(|user| user.id == user_id).cloned())
    }
}

/// Accepts a fixed set of tokens.
#[derive(Debug, Default)]
pub struct StaticTokens(pub HashMap<String, Claims>);

#[async_trait]
impl TokenVerifier for StaticTokens {
    async fn verify(&self, token: &str) -> AppResult<Claims> {
        let claims = self.0.get(token).cloned();
        Ok(claims.ok_or_else(|| DomainError::NotAuthenticated("invalid token".to_owned()))?)
    }
}
