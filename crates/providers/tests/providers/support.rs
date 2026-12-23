use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use cyberarche_providers::{READ_TIMEOUT, client};
use reqwest::{Client, Url};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

/// A request as the server received it.
#[derive(Clone)]
pub struct Request {
    pub method: Method,
    /// Still encoded.
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Request {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .map_or("", |value| value.to_str().unwrap())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    pub fn form(&self) -> HashMap<String, String> {
        read_query(Some(std::str::from_utf8(&self.body).unwrap()))
    }
}

fn read_query(query: Option<&str>) -> HashMap<String, String> {
    let url = Url::parse(&format!("http://x/?{}", query.unwrap_or_default())).unwrap();
    url.query_pairs().into_owned().collect()
}

type Handler = dyn Fn(&Request) -> Response + Send + Sync;

struct Shared {
    handler: Box<Handler>,
    requests: Mutex<Vec<Request>>,
}

/// Answers every request with a function and remembers the requests.
pub struct Server {
    pub url: String,
    shared: Arc<Shared>,
}

impl Server {
    pub async fn start(handler: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            handler: Box::new(handler),
            requests: Mutex::default(),
        });
        let app = Router::new().fallback(answer).with_state(shared.clone());
        let url = serve(app).await;
        Self { url, shared }
    }

    pub async fn json(status: u16, body: Value) -> Self {
        Self::start(move |_| json(status, body.clone())).await
    }

    pub fn requests(&self) -> Vec<Request> {
        self.shared.requests.lock().unwrap().clone()
    }

    /// The only request there was.
    pub fn request(&self) -> Request {
        let requests = self.requests();
        assert_eq!(requests.len(), 1);
        requests.into_iter().next().unwrap()
    }
}

async fn answer(
    State(shared): State<Arc<Shared>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request {
        method,
        path: uri.path().to_owned(),
        query: read_query(uri.query()),
        headers,
        body,
    };
    shared.requests.lock().unwrap().push(request.clone());
    (shared.handler)(&request)
}

/// Serves on a free local port and returns the base URL.
pub async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

pub fn json(status: u16, body: Value) -> Response {
    (StatusCode::from_u16(status).unwrap(), axum::Json(body)).into_response()
}

/// An address at which nothing listens.
pub const DOWN: &str = "http://127.0.0.1:1";

pub fn http() -> Client {
    client(READ_TIMEOUT).unwrap()
}
