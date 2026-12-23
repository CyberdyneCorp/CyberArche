use anyhow::{Context, anyhow};
use cyberarche_application::{AppError, AppResult};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, Response, Url};
use serde_json::Value;
use std::time::Duration;

/// How long a service may stay silent.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// A client to share between adapters. Redirects are not followed.
pub fn client(read_timeout: Duration) -> AppResult<Client> {
    let client = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(read_timeout)
        .redirect(Policy::none())
        .build();
    Ok(client.context("cannot create an HTTP client")?)
}

/// The API of a service below its base URL.
#[derive(Debug, Clone)]
pub(crate) struct Api {
    pub http: Client,
    base: Url,
}

impl Api {
    pub fn new(http: Client, base_url: &str) -> AppResult<Self> {
        let base = Url::parse(base_url).with_context(|| format!("invalid URL {base_url:?}"))?;
        let is_http = matches!(base.scheme(), "http" | "https");
        if !is_http {
            return Err(anyhow!("{base_url:?} is not an HTTP URL").into());
        }
        Ok(Self { http, base })
    }

    /// The URL of `path`, in which every `{}` stands for one of the `values`.
    /// Values are encoded, so that they cannot lead to another endpoint.
    pub fn url(&self, path: &str, values: &[&str]) -> Url {
        let mut url = self.base.clone();
        let mut values = values.iter();
        let segments = path.split('/').map(|segment| match segment {
            "{}" => values.next().copied().unwrap_or_default(),
            literal => literal,
        });
        // An HTTP URL always has path segments.
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(segments);
        }
        url
    }
}

pub(crate) async fn send(request: RequestBuilder) -> anyhow::Result<Response> {
    // The URL may contain what the user searched for.
    let response = request.send().await.map_err(reqwest::Error::without_url);
    response.context("cannot reach the service")
}

/// Fails with the status unless the request was successful.
pub(crate) async fn send_ok(request: RequestBuilder) -> AppResult<Response> {
    let response = send(request).await?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = format!("the service answered with status {status}");
    Err(AppError::upstream(status.as_u16(), &message))
}

pub(crate) async fn read_json(response: Response) -> anyhow::Result<Value> {
    let body = response.json().await.map_err(reqwest::Error::without_url);
    body.context("the service did not answer with JSON")
}

pub(crate) async fn send_json(request: RequestBuilder) -> AppResult<Value> {
    Ok(read_json(send_ok(request).await?).await?)
}
