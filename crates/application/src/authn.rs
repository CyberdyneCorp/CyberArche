//! Who is calling. Every surface identifies its callers here, and only by
//! verified tokens; nothing else in a request says who sent it.

use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::identity::TokenVerifier;

/// The token in an `Authorization` header.
pub fn bearer_token(header: Option<&str>) -> AppResult<&str> {
    header
        .and_then(|header| header.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
        .filter(|token| !token.is_empty())
        .ok_or_else(|| AppError::not_authenticated("missing bearer token"))
}

pub async fn authenticate(tokens: &dyn TokenVerifier, token: &str) -> AppResult<CallerContext> {
    let claims = tokens.verify(token).await?;
    Ok(CallerContext {
        user_id: claims.subject.into(),
        tenant_id: claims.tenant_id.into(),
        email: claims.email,
        scopes: claims.scopes,
        is_service: claims.is_service,
        is_changing: false,
    })
}
