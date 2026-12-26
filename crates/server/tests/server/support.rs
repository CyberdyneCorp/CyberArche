use crate::empty_database::EmptyDatabase;
use axum::Router;
use cyberarche_application::memory::{MemoryDirectory, StaticTokens};
use cyberarche_application::ports::crdt::CrdtEngine;
use cyberarche_application::ports::identity::{Claims, DirectoryUser};
use cyberarche_crdt::YrsEngine;
use cyberarche_domain::memberships::{Role, WorkspaceMembership};
use cyberarche_server::{Container, Environment, Overrides, Settings, api, mcp};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, redirect};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

pub const V1: &str = "/api/v1";

const PATIENCE: Duration = Duration::from_secs(10);

/// Tokens are the name of their user and `-token`.
pub fn tokens() -> Arc<StaticTokens> {
    let claims = |subject: &str, tenant: &str| Claims {
        subject: subject.to_owned(),
        tenant_id: tenant.to_owned(),
        email: Some(format!("{subject}@{tenant}.test")),
        scopes: BTreeSet::new(),
        is_service: false,
    };
    let colleagues = ["alice", "bob", "carol", "dave", "eve"];
    let colleagues = colleagues.map(|user| (user, claims(user, "acme")));
    let users = colleagues
        .into_iter()
        .chain([("mallory", claims("mallory", "globex"))]);
    let tokens: HashMap<_, _> = users
        .map(|(user, claims)| (format!("{user}-token"), claims))
        .collect();
    Arc::new(StaticTokens(tokens))
}

/// Settings of a deployment that talks to no other service, with changes given
/// as names without the prefix.
pub fn settings(changes: &[(&str, &str)]) -> Settings {
    let alone = [
        "auth_base_url",
        "rag_base_url",
        "dao_url",
        "meetings_url",
        "interpreter_url",
    ];
    let alone = alone.map(|name| (name, ""));
    let secret = [("rag_webhook_secret", "hook-secret")];
    let variables = alone.iter().chain(&secret).chain(changes);
    let variables =
        variables.map(|(name, value)| (format!("CYBERARCHE_{name}"), (*value).to_owned()));
    Settings::read(&Environment::with_file(variables, "")).unwrap()
}

/// Lists the users of `tokens` in their organizations.
fn directory() -> MemoryDirectory {
    let mut organizations = HashMap::<_, Vec<_>>::new();
    for claims in tokens().0.values() {
        let user = DirectoryUser {
            id: claims.subject.clone(),
            email: claims.email.clone(),
            avatar_url: None,
            is_active: true,
        };
        let users = organizations.entry(claims.tenant_id.clone()).or_default();
        users.push(user);
    }
    MemoryDirectory(organizations)
}

pub fn with_tokens() -> Overrides {
    Overrides {
        tokens: Some(tokens()),
        directory: Some(Arc::new(directory())),
        ..Overrides::default()
    }
}

/// A running service.
pub struct Service {
    pub container: Container,
    pub settings: Settings,
    pub url: String,
}

impl Service {
    pub async fn start() -> Self {
        Self::with(&[], with_tokens()).await
    }

    /// On a migrated PostgreSQL database.
    pub async fn on(database: &EmptyDatabase) -> Self {
        let changes = [
            ("backend", "postgres"),
            ("database_url", database.url.as_str()),
            (
                "connector_secret_key",
                "a-test-key-of-at-least-32-characters",
            ),
        ];
        Self::with(&changes, with_tokens()).await
    }

    pub async fn with(changes: &[(&str, &str)], overrides: Overrides) -> Self {
        let settings = settings(changes);
        let container = Container::build(&settings, overrides).await.unwrap();
        let url = serve_api(&settings, &container).await;
        Self {
            container,
            settings,
            url,
        }
    }

    pub fn anonymous(&self) -> Client {
        Client::new(&self.url)
    }

    pub fn user(&self, name: &str) -> Client {
        self.anonymous().bearer(&format!("{name}-token"))
    }

    pub fn alice(&self) -> Client {
        self.user("alice")
    }

    pub async fn mcp(&self) -> String {
        serve_with_addresses(mcp(&self.settings, &self.container)).await
    }

    pub async fn grant(&self, workspace: &Value, user: &str, role: Role) {
        let membership = WorkspaceMembership {
            workspace_id: id(workspace).into(),
            user_id: user.into(),
            role,
            granted_at: chrono::Utc::now(),
        };
        let memberships = &self.container.repositories.memberships;
        memberships.add_workspace_member(&membership).await.unwrap();
    }

    pub async fn sync(&self, document: &Value, user: &str) -> Socket {
        Socket::open(&self.url, id(document), Some(&format!("{user}-token"))).await
    }
}

pub async fn serve_api(settings: &Settings, container: &Container) -> String {
    serve_with_addresses(api(settings, container).unwrap()).await
}

pub async fn serve_with_addresses(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Sends requests as one user.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    url: String,
    headers: HeaderMap,
}

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    pub fn header(&self, name: &str) -> &str {
        let value = self.headers.get(name);
        value.map_or("", |value| value.to_str().unwrap())
    }

    pub fn expect(&self, status: u16) -> Value {
        let text = String::from_utf8_lossy(&self.body);
        assert_eq!(self.status, status, "{text}");
        self.json()
    }
}

impl Client {
    pub fn new(url: &str) -> Self {
        let http = reqwest::Client::builder().redirect(redirect::Policy::none());
        Self {
            http: http.build().unwrap(),
            url: url.to_owned(),
            headers: HeaderMap::new(),
        }
    }

    pub fn header(&self, name: &str, value: &str) -> Self {
        let mut client = self.clone();
        let name: HeaderName = name.parse().unwrap();
        client.headers.insert(name, value.parse().unwrap());
        client
    }

    pub fn bearer(&self, token: &str) -> Self {
        self.header(AUTHORIZATION.as_str(), &format!("Bearer {token}"))
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{path}", self.url);
        self.http.request(method, url).headers(self.headers.clone())
    }

    async fn reply(request: reqwest::RequestBuilder) -> Reply {
        let response = request.send().await.unwrap();
        Reply {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.bytes().await.unwrap().to_vec(),
        }
    }

    /// Paths of this and the other requests are below `/api/v1`.
    pub async fn send(&self, method: Method, path: &str, body: Option<Value>) -> Reply {
        let mut request = self.request(method, &format!("{V1}{path}"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        Self::reply(request).await
    }

    pub async fn get(&self, path: &str) -> Reply {
        self.send(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Reply {
        self.send(Method::POST, path, Some(body)).await
    }

    /// A POST request without a body.
    pub async fn act(&self, path: &str) -> Reply {
        self.send(Method::POST, path, None).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Reply {
        self.send(Method::PATCH, path, Some(body)).await
    }

    pub async fn put(&self, path: &str, body: Value) -> Reply {
        self.send(Method::PUT, path, Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Reply {
        self.send(Method::DELETE, path, None).await
    }

    pub async fn upload(&self, path: &str, name: &str, content: &[u8], kind: &str) -> Reply {
        let part = Part::bytes(content.to_vec()).file_name(name.to_owned());
        let form = Form::new().part("file", part.mime_str(kind).unwrap());
        let request = self.request(Method::POST, &format!("{V1}{path}"));
        Self::reply(request.multipart(form)).await
    }

    /// Any path of the server, not only of the API.
    pub async fn raw(&self, method: Method, path: &str, body: Option<Value>) -> Reply {
        let mut request = self.request(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        Self::reply(request).await
    }

    /// The body of a successful GET request.
    pub async fn read(&self, path: &str) -> Value {
        self.get(path).await.expect(200)
    }

    /// The body of a POST request that created something.
    pub async fn create(&self, path: &str, body: Value) -> Value {
        self.post(path, body).await.expect(201)
    }

    pub async fn workspace(&self, name: &str) -> Value {
        self.create("/workspaces", json!({"name": name})).await
    }

    pub async fn teamspace(&self, workspace: &Value) -> Value {
        let path = format!("/workspaces/{}/teamspaces", id(workspace));
        self.create(&path, json!({"name": "Team"})).await
    }

    pub async fn document(&self, workspace: &Value, title: &str) -> Value {
        let body = json!({"workspace_id": id(workspace), "title": title});
        self.create("/documents", body).await
    }

    pub async fn team_document(&self, teamspace: &Value, title: &str) -> Value {
        let body = json!({
            "workspace_id": teamspace["workspace_id"],
            "teamspace_id": id(teamspace),
            "title": title,
        });
        self.create("/documents", body).await
    }

    pub async fn write(&self, document: &Value, blocks: Value) {
        let path = format!("/documents/{}/agent/blocks", id(document));
        self.create(&path, json!({"blocks": blocks})).await;
    }
}

pub fn id(value: &Value) -> &str {
    value["id"].as_str().unwrap()
}

/// One field of every item in a list.
pub fn pluck<'a>(list: &'a Value, field: &str) -> Vec<&'a str> {
    let items = list.as_array().unwrap().iter();
    items.map(|item| item[field].as_str().unwrap()).collect()
}

pub fn ids(list: &Value) -> Vec<&str> {
    pluck(list, "id")
}

pub fn paragraph(id: &str, text: &str) -> Value {
    json!({"id": id, "type": "paragraph", "data": {"text": text}})
}

/// A document update as an editor would send it.
pub fn edit(id: &str, text: &str) -> Vec<u8> {
    let empty = YrsEngine.merge(&[]).unwrap();
    let blocks = [paragraph(id, text)];
    YrsEngine.append_blocks(&empty, &blocks).unwrap()
}

/// The ids and texts of the blocks after these updates.
pub fn blocks_after(updates: &[&[u8]]) -> Vec<(String, String)> {
    let blocks = YrsEngine.read_blocks(updates).unwrap();
    let describe = |block: &Value| {
        let text = block["data"]["text"].as_str().unwrap_or_default();
        (id(block).to_owned(), text.to_owned())
    };
    blocks.iter().map(describe).collect()
}

/// A connection to the realtime relay.
pub struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Socket {
    pub async fn open(url: &str, document: &str, token: Option<&str>) -> Self {
        let path = format!("/documents/{document}/sync");
        Self::open_path(url, &path, token).await
    }

    pub async fn open_path(url: &str, path: &str, token: Option<&str>) -> Self {
        let url = format!("{}{V1}{path}", url.replace("http://", "ws://"));
        let mut request = url.into_client_request().unwrap();
        if let Some(token) = token {
            let offer = format!("bearer, {token}").parse().unwrap();
            request
                .headers_mut()
                .insert("sec-websocket-protocol", offer);
        }
        Self(connect_async(request).await.unwrap().0)
    }

    async fn next(&mut self) -> Message {
        // Pings must not extend the wait.
        let next = async {
            loop {
                let message = self.0.next().await.unwrap().unwrap();
                if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
                    return message;
                }
            }
        };
        timeout(PATIENCE, next).await.expect("a message in time")
    }

    /// The next document update. Like a client that does not know them, this skips
    /// messages about the user's role.
    pub async fn update(&mut self) -> Vec<u8> {
        let frame = loop {
            match self.next().await {
                Message::Binary(frame) => break frame,
                Message::Text(text) if text.contains(r#""type":"access""#) => {}
                other => panic!("expected a binary frame, got {other:?}"),
            }
        };
        assert_eq!(frame[0], cyberarche_http::FRAME_UPDATE);
        frame[1..].to_vec()
    }

    pub async fn notice(&mut self) -> Value {
        let Message::Text(text) = self.next().await else {
            panic!("expected a text frame");
        };
        serde_json::from_str(&text).unwrap()
    }

    pub async fn close_code(&mut self) -> u16 {
        match self.next().await {
            Message::Close(Some(frame)) => frame.code.into(),
            other => panic!("expected a close frame, got {other:?}"),
        }
    }

    /// Skips everything before the end of the connection.
    pub async fn close_code_after_all(&mut self) -> u16 {
        loop {
            if let Message::Close(Some(frame)) = self.next().await {
                return frame.code.into();
            }
        }
    }

    pub async fn send_update(&mut self, update: &[u8]) {
        let frame = [&[cyberarche_http::FRAME_UPDATE], update].concat();
        self.0.send(Message::Binary(frame.into())).await.unwrap();
    }
}

/// Calls the tools of an MCP server.
pub struct Mcp(Client);

impl Mcp {
    pub fn new(url: &str) -> Self {
        let client = Client::new(url);
        Self(client.header("accept", "application/json, text/event-stream"))
    }

    pub fn as_user(&self, name: &str) -> Self {
        Self(self.0.bearer(&format!("{name}-token")))
    }

    pub fn authorization(&self, value: &str) -> Self {
        Self(self.0.header("authorization", value))
    }

    pub async fn rpc(&self, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let reply = self.0.raw(Method::POST, "/mcp", Some(body)).await;
        reply.expect(200)["result"].clone()
    }

    /// The structured result, or the text of the error.
    pub async fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({"name": tool, "arguments": arguments});
        let result = self.rpc("tools/call", params).await;
        if result["isError"] == true {
            return Err(result["content"][0]["text"].as_str().unwrap().to_owned());
        }
        Ok(result["structuredContent"].clone())
    }

    pub async fn tool_names(&self) -> Vec<String> {
        let tools = self.rpc("tools/list", json!({})).await;
        let names = pluck(&tools["tools"], "name").into_iter();
        names.map(str::to_owned).collect()
    }
}
