//! Replicas share the database and the bus, and keep nothing of their own
//! (architecture-quality spec).

use crate::support::{Client, Service, id, ids, serve_api};
use axum::extract::ws::Message;
use cyberarche_application::memory::MemoryBus;
use cyberarche_domain::ids::DocumentId;
use cyberarche_http::{DocumentPeers, FRAME_CONTROL, FRAME_UPDATE, Peer};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

async fn next(peer: &mut Peer) -> Message {
    let next = timeout(Duration::from_secs(5), peer.next()).await;
    next.expect("a frame in time").unwrap()
}

/// Everything published before has been handled when this one arrives.
async fn assert_nothing_but(peer: &mut Peer, last: &[u8]) {
    assert_eq!(next(peer).await, Message::Binary(last.to_vec().into()));
}

#[tokio::test]
async fn any_replica_serves_any_request_without_sticky_sessions() {
    let service = Service::start().await;
    let other = serve_api(&service.settings, &service.container).await;
    let one = service.alice();
    let two = Client::new(&other).bearer("alice-token");
    let workspace = one.workspace("Shared").await;
    let document = two.document(&workspace, "From replica two").await;
    let read = one.read(&format!("/documents/{}", id(&document))).await;
    assert_eq!(read["title"], "From replica two");
    assert_eq!(ids(&two.read("/workspaces").await), [id(&workspace)]);
}

#[tokio::test]
async fn frames_cross_relay_instances_via_the_bus() {
    let bus = Arc::new(MemoryBus::default());
    let (here, there) = (DocumentPeers::new(bus.clone()), DocumentPeers::new(bus));
    let document = DocumentId::from("doc-1");
    let mut sender = here.join(&document).await.unwrap();
    let mut local = here.join(&document).await.unwrap();
    let mut remote = there.join(&document).await.unwrap();

    let frame = [&[FRAME_UPDATE], b"crdt-update".as_slice()].concat();
    here.publish(&document, sender.id(), &frame).await.unwrap();
    let expected = Message::Binary(frame.into());
    assert_eq!(next(&mut local).await, expected);
    assert_eq!(next(&mut remote).await, expected);

    let control = [&[FRAME_CONTROL], br#"{"x":1}"#.as_slice()].concat();
    here.publish(&document, sender.id(), &control)
        .await
        .unwrap();
    assert_eq!(next(&mut remote).await, Message::Text(r#"{"x":1}"#.into()));

    // The sender got neither.
    let last = [FRAME_UPDATE, b'z'];
    there.publish(&document, remote.id(), &last).await.unwrap();
    assert_nothing_but(&mut sender, &last).await;
}

#[tokio::test]
async fn unknown_frame_types_are_ignored_by_delivery() {
    let peers = DocumentPeers::new(Arc::new(MemoryBus::default()));
    let document = DocumentId::from("doc-2");
    let mut peer = peers.join(&document).await.unwrap();
    peers.publish(&document, Uuid::nil(), b"").await.unwrap();
    let own = [FRAME_UPDATE, b'u'];
    peers.publish(&document, peer.id(), &own).await.unwrap();
    let last = [FRAME_UPDATE, b'z'];
    peers.publish(&document, Uuid::nil(), &last).await.unwrap();
    assert_nothing_but(&mut peer, &last).await;
}
