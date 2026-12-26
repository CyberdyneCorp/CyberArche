//! The relay for document edits and presence (realtime-collaboration spec).
//!
//! Binary frames start with their type: `0x00` is a document update, which is
//! stored and broadcast, and `0x01` is presence, which is only broadcast. Text
//! frames are JSON messages from the server, and clients ignore those they do not
//! know. A client first gets its role as `{"type":"access","role":"viewer"}`, then
//! the current document. It gets its role again when that changes or an edit was
//! refused, and `{"type":"annotations_changed"}` when it should read the
//! annotations again.
//!
//! The token travels as a WebSocket subprotocol (`bearer, <token>`) and never in
//! the URL, which ends up in logs (security audit F-012).
//!
//! Access is checked when a client joins, with every edit it sends, and again with
//! every ping, so a client that has lost it is disconnected. The role that a client
//! was told is only for display. While the relationship graph decides, a change of access
//! in the workspace of the document has the client checked within a second as well.
//!
//! Frames go through the bus, so clients of different replicas see each other. A
//! client that may have missed a frame is disconnected: it connects again and
//! gets the current document.

use crate::ApiState;
use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::header::SEC_WEBSOCKET_PROTOCOL;
use axum::response::Response;
use axum::routing::any;
use cyberarche_application::authn::authenticate;
use cyberarche_application::authz::AccessListener;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::bus::{PeerBus, SUBSCRIPTION_CAPACITY, Subscription};
use cyberarche_application::use_cases::realtime::{
    FRAME_CONTROL, ORIGIN_BYTES, peer_channel, updates_channel,
};
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::DomainError;
use cyberarche_domain::ids::{DocumentId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use parking_lot::Mutex;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::{Instant, Interval, MissedTickBehavior, interval, sleep_until, timeout};
use uuid::Uuid;

pub const FRAME_UPDATE: u8 = 0x00;
pub const FRAME_AWARENESS: u8 = 0x01;

const SUBPROTOCOL: &str = "bearer";
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// How often a connection is pinged and its access checked again.
pub const PING_INTERVAL: Duration = Duration::from_secs(20);
/// Without any sign of life for this long, a client is gone.
const SILENCE_LIMIT: Duration = Duration::from_secs(45);
/// After a change of access the connections of its workspace are checked again within this
/// time.
const EXTRA_CHECK_SPREAD: Duration = Duration::from_secs(1);
const SEND_TIMEOUT: Duration = Duration::from_secs(20);

const CLOSE_INTERNAL: u16 = 1011;
const CLOSE_TRY_AGAIN: u16 = 1013;
const CLOSE_UNAUTHENTICATED: u16 = 4401;
const CLOSE_FORBIDDEN: u16 = 4403;
const CLOSE_NOT_FOUND: u16 = 4404;

pub fn routes() -> Router<ApiState> {
    Router::new().route("/api/v1/documents/{document_id}/sync", any(sync))
}

fn tagged(kind: u8, payload: &[u8]) -> Vec<u8> {
    [&[kind], payload].concat()
}

#[derive(Clone)]
struct Relayed {
    /// The connection that sent it and must not get it back.
    origin: Option<Uuid>,
    message: Message,
}

impl Relayed {
    /// From the peer channel: the id of the sender, then the frame.
    fn from_peer(message: &[u8]) -> Option<Self> {
        let (origin, frame) = message.split_at_checked(ORIGIN_BYTES)?;
        let message = match frame.split_first()? {
            (&FRAME_CONTROL, text) => {
                Message::Text(String::from_utf8_lossy(text).into_owned().into())
            }
            _ => Message::Binary(Bytes::copy_from_slice(frame)),
        };
        Some(Self {
            origin: Uuid::from_slice(origin).ok(),
            message,
        })
    }

    /// From the update channel, on which every surface that edits documents
    /// publishes bare updates.
    fn from_update(update: &[u8]) -> Option<Self> {
        let frame = || Message::Binary(tagged(FRAME_UPDATE, update).into());
        (!update.is_empty()).then(|| Self {
            origin: None,
            message: frame(),
        })
    }
}

type Rooms = Mutex<HashMap<DocumentId, broadcast::Sender<Relayed>>>;

/// The connections of this replica. Those to one document share its
/// subscriptions to the bus.
pub struct DocumentPeers {
    bus: Arc<dyn PeerBus>,
    rooms: Arc<Rooms>,
}

/// One connection to a document.
pub struct Peer {
    id: Uuid,
    frames: broadcast::Receiver<Relayed>,
}

impl Peer {
    fn new(room: &broadcast::Sender<Relayed>) -> Self {
        Self {
            id: Uuid::new_v4(),
            frames: room.subscribe(),
        }
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    /// The next frame from others. `None` means that frames may be missing.
    pub async fn next(&mut self) -> Option<Message> {
        loop {
            let relayed = self.frames.recv().await.ok()?;
            if relayed.origin != Some(self.id) {
                return Some(relayed.message);
            }
        }
    }
}

impl DocumentPeers {
    pub fn new(bus: Arc<dyn PeerBus>) -> Self {
        Self {
            bus,
            rooms: Arc::default(),
        }
    }

    /// From here on the peer gets every frame, until it is dropped.
    pub async fn join(&self, document: &DocumentId) -> AppResult<Peer> {
        if let Some(room) = self.rooms.lock().get(document) {
            return Ok(Peer::new(room));
        }
        let peers = self.bus.subscribe(&peer_channel(document)).await?;
        let updates = self.bus.subscribe(&updates_channel(document)).await?;
        let mut rooms = self.rooms.lock();
        // Someone else may have opened the room in the meantime.
        if let Some(room) = rooms.get(document) {
            return Ok(Peer::new(room));
        }
        let (room, _) = broadcast::channel(SUBSCRIPTION_CAPACITY);
        let peer = Peer::new(&room);
        rooms.insert(document.clone(), room.clone());
        let rooms = self.rooms.clone();
        tokio::spawn(relay(rooms, document.clone(), room, peers, updates));
        Ok(peer)
    }

    pub async fn publish(
        &self,
        document: &DocumentId,
        origin: Uuid,
        frame: &[u8],
    ) -> AppResult<()> {
        let message = [origin.as_bytes(), frame].concat();
        self.bus.publish(&peer_channel(document), &message).await
    }
}

/// Passes frames from the bus to a room until the room is empty or the bus is
/// lost, which disconnects everyone in it.
async fn relay(
    rooms: Arc<Rooms>,
    document: DocumentId,
    room: broadcast::Sender<Relayed>,
    mut peers: Subscription,
    mut updates: Subscription,
) {
    loop {
        let received = tokio::select! {
            message = peers.recv() => message.map(|message| Relayed::from_peer(&message)),
            update = updates.recv() => update.map(|update| Relayed::from_update(&update)),
            () = room.closed() => {
                // Joining takes the same lock, so nobody can enter a closed room.
                let mut rooms = rooms.lock();
                if room.receiver_count() > 0 {
                    continue;
                }
                rooms.remove(&document);
                return;
            }
        };
        let Some(frame) = received else {
            rooms.lock().remove(&document);
            return;
        };
        if let Some(frame) = frame {
            // It fails only when the room is empty.
            let _ = room.send(frame);
        }
    }
}

fn token_from(headers: &HeaderMap) -> Option<String> {
    let offered = headers.get_all(SEC_WEBSOCKET_PROTOCOL).iter();
    let offered = offered.filter_map(|value| value.to_str().ok());
    let mut offered = offered.flat_map(|value| value.split(',')).map(str::trim);
    let is_bearer = offered.next() == Some(SUBPROTOCOL);
    let token = offered.next().filter(|token| !token.is_empty());
    token.filter(|_| is_bearer).map(str::to_owned)
}

async fn sync(
    State(state): State<ApiState>,
    Path(document): Path<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let token = token_from(&headers);
    upgrade
        .protocols([SUBPROTOCOL])
        .max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| serve(state, document.into(), token, socket))
}

/// Refusals are sent as close codes after the handshake. Browsers do not show why
/// a handshake failed, and the client must tell an expired token, with which it
/// tries again, from a forbidden document.
async fn serve(
    state: ApiState,
    document: DocumentId,
    token: Option<String>,
    mut socket: WebSocket,
) {
    let code = match connect(&state, &document, token).await {
        Ok((mut connection, current)) => {
            let code = connection.run(&mut socket, current).await;
            connection.say_goodbye().await;
            code
        }
        Err(error) => Some(close_code(&error)),
    };
    if let Some(code) = code {
        let reason = "".into();
        let close = Message::Close(Some(CloseFrame { code, reason }));
        // The client may already be gone.
        let _ = timeout(SEND_TIMEOUT, socket.send(close)).await;
    }
}

fn close_code(error: &AppError) -> u16 {
    match error.domain() {
        Some(DomainError::NotAuthenticated(_)) => CLOSE_UNAUTHENTICATED,
        Some(DomainError::NotAuthorized(_)) => CLOSE_FORBIDDEN,
        Some(DomainError::NotFound(_)) => CLOSE_NOT_FOUND,
        Some(DomainError::UpstreamUnavailable(_)) => {
            tracing::warn!(%error, "realtime connection closed without an answer");
            CLOSE_TRY_AGAIN
        }
        _ => {
            tracing::error!(error = format!("{error:#}"), "realtime connection failed");
            CLOSE_INTERNAL
        }
    }
}

/// Returns the connection and the current document.
async fn connect(
    state: &ApiState,
    document: &DocumentId,
    token: Option<String>,
) -> AppResult<(Connection, Vec<u8>)> {
    let token = token.ok_or_else(|| AppError::not_authenticated("missing token"))?;
    let caller = authenticate(&*state.tokens, &token).await?;
    // Joined before the document is read, so that no edit falls in between.
    let peer = state.peers.join(document).await?;
    // Followed before the role is read, for the same reason.
    let news = state.access_news.as_ref().map(|news| news.listen());
    let joined = state.cases.realtime.join(&caller, document).await?;
    let connection = Connection {
        state: state.clone(),
        document: document.clone(),
        caller,
        extra_check: ExtraCheck {
            news,
            workspace: joined.workspace,
            delay: spread(peer.id),
            at: None,
        },
        peer,
        role: joined.role,
        refused: false,
    };
    Ok((connection, joined.state))
}

/// Different for each connection, so that a change does not have all of them checked at the
/// same moment.
fn spread(connection: Uuid) -> Duration {
    let part = connection.as_u128() % EXTRA_CHECK_SPREAD.as_millis();
    Duration::from_millis(part as u64)
}

/// The check of a connection after a change of access, besides those with the pings.
struct ExtraCheck {
    news: Option<AccessListener>,
    workspace: WorkspaceId,
    delay: Duration,
    /// Set from a change until its check.
    at: Option<Instant>,
}

impl ExtraCheck {
    /// Completes when access has to be checked. It can be dropped and called again without
    /// missing a change.
    async fn due(&mut self) {
        let Some(news) = &mut self.news else {
            return std::future::pending().await;
        };
        let at = match self.at {
            Some(at) => at,
            None => {
                news.changed(&self.workspace).await;
                *self.at.insert(Instant::now() + self.delay)
            }
        };
        sleep_until(at).await;
        self.at = None;
        news.skip_past();
    }
}

struct Connection {
    state: ApiState,
    document: DocumentId,
    caller: CallerContext,
    peer: Peer,
    extra_check: ExtraCheck,
    /// What the client was last told.
    role: Role,
    /// Whether an edit was refused since then. The client is read-only from there on
    /// until it is told a role, even if that is the same as before.
    refused: bool,
}

impl Connection {
    /// Runs until the connection ends, and returns the code to close it with if
    /// the client has not closed it.
    async fn run(&mut self, socket: &mut WebSocket, current: Vec<u8>) -> Option<u16> {
        self.greet(socket, &current).await.ok()?;
        let mut pings = interval(self.state.ping_interval);
        pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut last_seen = Instant::now();
        loop {
            match self.next(socket, &mut pings, &mut last_seen).await {
                Ok(Some(message)) => send(socket, message).await.ok()?,
                Ok(None) => {}
                Err(code) => return code,
            }
        }
    }

    /// Returns what to send next, if anything. An error ends the connection as `run`
    /// does.
    async fn next(
        &mut self,
        socket: &mut WebSocket,
        pings: &mut Interval,
        last_seen: &mut Instant,
    ) -> Result<Option<Message>, Option<u16>> {
        tokio::select! {
            incoming = socket.recv() => {
                *last_seen = Instant::now();
                let message = incoming.and_then(Result::ok).ok_or(None)?;
                let handled = self.handle(message).await;
                handled.map_err(|error| Some(close_code(&error)))
            }
            frame = self.peer.next() => frame.map(Some).ok_or(Some(CLOSE_TRY_AGAIN)),
            () = self.extra_check.due() => self.check_access().await.map_err(Some),
            _ = pings.tick() => {
                if last_seen.elapsed() > SILENCE_LIMIT {
                    return Err(None);
                }
                self.keep_alive(socket).await.map(Some)
            }
        }
    }

    async fn greet(&self, socket: &mut WebSocket, current: &[u8]) -> Result<(), Gone> {
        send(socket, access_notice(self.role)).await?;
        let current = Message::Binary(tagged(FRAME_UPDATE, current).into());
        send(socket, current).await
    }

    /// Returns the ping to send after checking access. An error ends the connection
    /// as `run` does.
    async fn keep_alive(&mut self, socket: &mut WebSocket) -> Result<Message, Option<u16>> {
        if let Some(notice) = self.check_access().await.map_err(Some)? {
            send(socket, notice).await.map_err(|Gone| None)?;
        }
        Ok(Message::Ping(Bytes::new()))
    }

    /// Returns what to tell the client when its role has changed or an edit was
    /// refused, and fails with the code to close with. Access is not kept on an
    /// unknown answer: the client connects again, which checks it anew.
    async fn check_access(&mut self) -> Result<Option<Message>, u16> {
        let realtime = &self.state.cases.realtime;
        let check = realtime.check_access(&self.caller, &self.document);
        let Ok(checked) = timeout(self.state.ping_interval, check).await else {
            tracing::warn!("checking the access of a realtime connection took too long");
            return Err(CLOSE_TRY_AGAIN);
        };
        let role = checked.map_err(|error| match close_code(&error) {
            CLOSE_INTERNAL => CLOSE_TRY_AGAIN,
            code => code,
        })?;
        let refused = std::mem::take(&mut self.refused);
        let told = std::mem::replace(&mut self.role, role);
        Ok((refused || role != told).then(|| access_notice(role)))
    }

    /// Returns what to answer. Unknown frames are ignored, so that newer clients
    /// can send them.
    async fn handle(&mut self, message: Message) -> AppResult<Option<Message>> {
        let Message::Binary(frame) = message else {
            return Ok(None);
        };
        match frame.split_first() {
            Some((&FRAME_AWARENESS, _)) => {
                let peers = &self.state.peers;
                peers.publish(&self.document, self.peer.id, &frame).await?;
                Ok(None)
            }
            Some((&FRAME_UPDATE, update)) => self.apply(update).await,
            _ => Ok(None),
        }
    }

    /// The client gets its own update back over the bus, which tells it that the
    /// update was stored.
    async fn apply(&mut self, update: &[u8]) -> AppResult<Option<Message>> {
        let realtime = &self.state.cases.realtime;
        let applied = realtime.apply(&self.caller, &self.document, update, None);
        let name = match applied.await {
            Ok(()) => return Ok(None),
            Err(AppError::Domain(DomainError::NotAuthorized(_))) => {
                self.refused = true;
                "NotAuthorized"
            }
            Err(AppError::Domain(DomainError::ValidationFailed(_))) => "ValidationFailed",
            Err(error) => return Err(error),
        };
        let error = json!({"type": "error", "error": name});
        Ok(Some(Message::Text(error.to_string().into())))
    }

    async fn say_goodbye(&self) {
        let goodbye = json!({"type": "presence_left", "user_id": self.caller.user_id});
        let frame = tagged(FRAME_CONTROL, goodbye.to_string().as_bytes());
        let sent = self
            .state
            .peers
            .publish(&self.document, self.peer.id, &frame);
        if let Err(error) = sent.await {
            tracing::warn!(%error, "could not announce that a user left");
        }
    }
}

fn access_notice(role: Role) -> Message {
    let notice = json!({"type": "access", "role": role});
    Message::Text(notice.to_string().into())
}

struct Gone;

async fn send(socket: &mut WebSocket, message: Message) -> Result<(), Gone> {
    match timeout(SEND_TIMEOUT, socket.send(message)).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(Gone),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn the_token_is_the_second_subprotocol() {
        let token = |value: &'static str| {
            let value = HeaderValue::from_static(value);
            token_from(&HeaderMap::from_iter([(SEC_WEBSOCKET_PROTOCOL, value)]))
        };
        assert_eq!(token("bearer, abc").as_deref(), Some("abc"));
        assert_eq!(token("bearer,abc,x").as_deref(), Some("abc"));
        for value in ["bearer", "abc", "bearer, ", "abc, bearer", ""] {
            assert_eq!(token(value), None, "{value}");
        }
    }
}
