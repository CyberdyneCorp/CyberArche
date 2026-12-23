//! The people in the caller's organization (org-directory spec). Which one that
//! is comes from the verified token; no request can choose another.

use crate::ApiState;
use crate::dto::response;
use crate::extract::{Params, Reply, Session, reply};
use crate::lax;
use axum::Router;
use axum::routing::get;
use cyberarche_application::ports::identity::{DirectoryPage, DirectoryUser};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};

const MAX_PAGE_SIZE: usize = 200;

pub fn routes() -> Router<ApiState> {
    Router::new().route("/api/v1/org/users", get(users))
}

response!(UserResponse from DirectoryUser {
    id: String,
    email: Option<String>,
    avatar_url: Option<String>,
    is_active: bool,
});

#[derive(Serialize)]
struct UsersResponse {
    users: Vec<UserResponse>,
    total: usize,
    page: usize,
    page_size: usize,
}

impl From<DirectoryPage> for UsersResponse {
    fn from(page: DirectoryPage) -> Self {
        Self {
            users: page.users.into_iter().map(Into::into).collect(),
            total: page.total,
            page: page.page,
            page_size: page.page_size,
        }
    }
}

#[derive(Deserialize)]
struct UsersQuery {
    search: Option<String>,
    #[serde(default = "first_page", deserialize_with = "page")]
    page: usize,
    #[serde(default = "default_size", deserialize_with = "page_size")]
    page_size: usize,
}

fn first_page() -> usize {
    1
}

fn default_size() -> usize {
    50
}

fn page<'de, D: Deserializer<'de>>(input: D) -> Result<usize, D::Error> {
    match lax::int(input)? {
        0 => Err(D::Error::custom("expected at least 1")),
        page => Ok(page),
    }
}

fn page_size<'de, D: Deserializer<'de>>(input: D) -> Result<usize, D::Error> {
    match page(input)? {
        size if size > MAX_PAGE_SIZE => Err(D::Error::custom("expected at most 200")),
        size => Ok(size),
    }
}

async fn users(session: Session, Params(query): Params<UsersQuery>) -> Reply<UsersResponse> {
    let directory = &session.cases.org_directory;
    let search = query.search.as_deref();
    let users = directory.list_org_users(&session.caller, search, query.page, query.page_size);
    reply(users.await?)
}
