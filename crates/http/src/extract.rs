use crate::decode;
use crate::error::{ApiError, Problem};
use crate::{ApiState, Cases};
use anyhow::anyhow;
use axum::Json;
use axum::body::Bytes;
use axum::extract::multipart::{Field, Multipart, MultipartError};
use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use cyberarche_application::AppResult;
use cyberarche_application::authn::{authenticate, bearer_token};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::knowledge::SourceFile;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;

pub type Reply<T> = Result<Json<T>, ApiError>;
/// Answers with 201.
pub type Created<T> = Result<(StatusCode, Json<T>), ApiError>;
/// Answers with 204.
pub type Done = Result<StatusCode, ApiError>;

pub fn reply<T>(value: impl Into<T>) -> Reply<T> {
    Ok(Json(value.into()))
}

pub fn created<T>(value: impl Into<T>) -> Created<T> {
    Ok((StatusCode::CREATED, Json(value.into())))
}

pub fn done() -> Done {
    Ok(StatusCode::NO_CONTENT)
}

pub fn list<D, R: From<D>>(items: Vec<D>) -> Reply<Vec<R>> {
    Ok(Json(items.into_iter().map(R::from).collect()))
}

/// An id from the client, where empty text means none.
pub fn optional_id<T: From<String>>(id: Option<String>) -> Option<T> {
    id.filter(|id| !id.is_empty()).map(T::from)
}

fn bearer(headers: &HeaderMap) -> AppResult<&str> {
    let header = headers.get(AUTHORIZATION);
    bearer_token(header.and_then(|header| header.to_str().ok()))
}

/// A verified caller and what they can use. Routes without it are public.
pub struct Session {
    pub cases: Cases,
    pub caller: CallerContext,
}

impl FromRequestParts<ApiState> for Session {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &ApiState) -> Result<Self, ApiError> {
        let token = bearer(&parts.headers)?;
        let caller = CallerContext {
            is_changing: !parts.method.is_safe(),
            ..authenticate(&*state.tokens, token).await?
        };
        let cases = state.cases.clone();
        Ok(Self { cases, caller })
    }
}

/// The caller's own token, for services that check access themselves. Use it
/// together with [`Session`], which verifies it.
pub struct AccessToken(pub String);

impl FromRequestParts<ApiState> for AccessToken {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &ApiState) -> Result<Self, ApiError> {
        Ok(Self(bearer(&parts.headers)?.to_owned()))
    }
}

/// The query string.
pub struct Params<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for Params<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ApiError> {
        let query = Query::<HashMap<String, String>>::try_from_uri(&parts.uri);
        let query = query.map_err(|_| invalid(&["query"], "Invalid query string"))?;
        let query = query.0.into_iter();
        let query = query.map(|(name, value)| (name, json!(value))).collect();
        Ok(Self(decode::from_value("query", Value::Object(query))?))
    }
}

/// A JSON body. A `Body<Option<T>>` may be left out.
pub struct Body<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let is_json = is_json(request.headers());
        let bytes = read(request, state).await?;
        if bytes.is_empty() {
            let absent = decode::from_value("body", Value::Null);
            return Ok(Self(absent.map_err(|_| decode::missing(&["body"]))?));
        }
        if !is_json {
            return Err(invalid(&["body"], "Input should be a JSON object").into());
        }
        Ok(Self(decode::from_json(&bytes)?))
    }
}

fn is_json(headers: &HeaderMap) -> bool {
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok());
    let kind = kind.unwrap_or_default().split(';').next();
    let kind = kind.unwrap_or_default().trim().to_ascii_lowercase();
    kind == "application/json" || (kind.starts_with("application/") && kind.ends_with("+json"))
}

async fn read<S: Send + Sync>(request: Request, state: &S) -> Result<Bytes, ApiError> {
    let bytes = Bytes::from_request(request, state).await;
    bytes.map_err(|_| {
        ApiError::Status(
            StatusCode::BAD_REQUEST,
            "There was an error reading the body",
        )
    })
}

/// The file in the form field `file`.
pub struct Upload(pub SourceFile);

impl<S: Send + Sync> FromRequest<S> for Upload {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let missing = || decode::missing(&["body", "file"]);
        let form = Multipart::from_request(request, state).await;
        let mut form = form.map_err(|_| missing())?;
        while let Some(field) = form
            .next_field()
            .await
            .map_err(|error| unreadable(&error))?
        {
            if field.name() == Some("file") {
                return Ok(Self(read_file(field).await?));
            }
        }
        Err(missing().into())
    }
}

async fn read_file(field: Field<'_>) -> Result<SourceFile, ApiError> {
    let Some(filename) = field.file_name().map(str::to_owned) else {
        return Err(invalid(&["body", "file"], "Expected a file").into());
    };
    let content_type = field.content_type().map(str::to_owned);
    let content = field.bytes().await.map_err(|error| unreadable(&error))?;
    Ok(SourceFile {
        filename: Some(filename)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "upload".to_owned()),
        content: content.into(),
        content_type: content_type.unwrap_or_else(|| "application/octet-stream".to_owned()),
    })
}

fn unreadable(error: &MultipartError) -> ApiError {
    if error.status().is_server_error() {
        return anyhow!("cannot read the form: {error}").into();
    }
    ApiError::Status(
        StatusCode::BAD_REQUEST,
        "There was an error parsing the body",
    )
}

fn invalid(location: &[&str], message: &str) -> Problem {
    Problem {
        kind: "value_error",
        message: message.to_owned(),
        ..decode::missing(location)
    }
}
