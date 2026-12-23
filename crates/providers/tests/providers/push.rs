//! Web push: messages are read here as a browser and a push service would.

use crate::notifications::notification;
use crate::support::{Request, Server, http, json};
use aes_gcm::aead::Aead;
use aes_gcm::{Aes128Gcm, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use chrono::{DateTime, Utc};
use cyberarche_application::memory::MemoryPushSubscriptions;
use cyberarche_application::ports::notifications::{
    NotificationChannel, PushSubscriptionRepository,
};
use cyberarche_domain::push::PushSubscription;
use cyberarche_providers::{VapidKey, WebPush};
use hkdf::Hkdf;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::{EncodePrivateKey, LineEnding};
use p256::{PublicKey, SecretKey, ecdh};
use serde_json::{Value, json};
use sha2::Sha256;
use std::sync::Arc;

const SECRET: [u8; 16] = [5; 16];
const SUBJECT: &str = "mailto:push@x";

fn browser_key() -> SecretKey {
    SecretKey::from_slice(&[7; 32]).unwrap()
}

fn server_key() -> SecretKey {
    SecretKey::from_slice(&[9; 32]).unwrap()
}

fn public(key: &SecretKey) -> Vec<u8> {
    key.public_key().to_sec1_point(false).as_bytes().to_vec()
}

fn subscription(endpoint: &str) -> PushSubscription {
    PushSubscription {
        tenant_id: "acme".into(),
        user_id: "bob".into(),
        endpoint: endpoint.into(),
        p256dh: BASE64.encode(public(&browser_key())),
        auth: BASE64.encode(SECRET),
        created_at: DateTime::UNIX_EPOCH,
    }
}

/// Answers 410 at `/gone`, 500 at `/flaky` and 201 elsewhere.
async fn push_service() -> Server {
    let server = Server::start(|request| match request.path.as_str() {
        "/gone" => json(410, json!({})),
        "/flaky" => json(500, json!({})),
        _ => json(201, json!({})),
    });
    server.await
}

/// Sends to the paths and returns the endpoints that are still subscribed.
async fn deliver(server: &Server, paths: &[&str]) -> Vec<String> {
    let subscriptions = Arc::new(MemoryPushSubscriptions::default());
    for path in paths {
        let endpoint = format!("{}{path}", server.url);
        subscriptions.add(&subscription(&endpoint)).await.unwrap();
    }
    let channel = WebPush {
        subscriptions: subscriptions.clone(),
        key: VapidKey::new(&BASE64.encode(server_key().to_bytes())).unwrap(),
        subject: SUBJECT.into(),
        http: http(),
    };
    assert_eq!(channel.name(), "push");
    channel.send(&notification("mention"), None).await.unwrap();
    let left = subscriptions
        .list_for_user(&"acme".into(), &"bob".into())
        .await
        .unwrap();
    let paths = left.iter().map(|s| s.endpoint.replace(&server.url, ""));
    paths.collect()
}

fn paths(server: &Server) -> Vec<String> {
    let requests = server.requests().into_iter();
    requests.map(|request| request.path).collect()
}

/// RFC 8291 from the browser's side.
fn decrypt(body: &[u8]) -> Value {
    let (salt, rest) = body.split_at(16);
    let (record_size, rest) = rest.split_at(4);
    assert_eq!(record_size, 4096_u32.to_be_bytes());
    assert_eq!(rest[0], 65);
    let (sender, encrypted) = rest[1..].split_at(65);
    let sender_key = PublicKey::from_sec1_bytes(sender).unwrap();
    let browser = browser_key();
    let shared = ecdh::diffie_hellman(browser.to_nonzero_scalar(), sender_key.as_affine());
    let info = [b"WebPush: info\0", public(&browser).as_slice(), sender].concat();
    let derive = |salt: &[u8], input: &[u8], info: &[u8], output: &mut [u8]| {
        Hkdf::<Sha256>::new(Some(salt), input)
            .expand(info, output)
            .unwrap();
    };
    let (mut input, mut key, mut nonce) = ([0; 32], [0; 16], [0; 12]);
    derive(&SECRET, shared.raw_secret_bytes(), &info, &mut input);
    derive(salt, &input, b"Content-Encoding: aes128gcm\0", &mut key);
    derive(salt, &input, b"Content-Encoding: nonce\0", &mut nonce);
    let decrypted = Aes128Gcm::new(&key.into())
        .decrypt(&nonce.into(), encrypted)
        .unwrap();
    let (end, message) = decrypted.split_last().unwrap();
    assert_eq!(*end, 2);
    serde_json::from_slice(message).unwrap()
}

/// The claims of the server's token, after a check of its signature.
fn read_authorization(request: &Request) -> Value {
    let header = request
        .header("authorization")
        .strip_prefix("vapid t=")
        .unwrap();
    let (token, key) = header.split_once(",k=").unwrap();
    assert_eq!(BASE64.decode(key).unwrap(), public(&server_key()));
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let signature = Signature::from_slice(&BASE64.decode(signature).unwrap()).unwrap();
    let key = VerifyingKey::from(server_key().public_key());
    key.verify(signed.as_bytes(), &signature).unwrap();
    let (header, claims) = signed.split_once('.').unwrap();
    let read = |part| -> Value { serde_json::from_slice(&BASE64.decode(part).unwrap()).unwrap() };
    assert_eq!(read(header), json!({"typ": "JWT", "alg": "ES256"}));
    read(claims)
}

#[tokio::test]
async fn channel_delivers_to_every_subscription() {
    let server = push_service().await;
    deliver(&server, &["/a", "/b"]).await;
    let mut delivered = paths(&server);
    delivered.sort();
    assert_eq!(delivered, ["/a", "/b"]);
    for request in server.requests() {
        assert_eq!(request.header("content-encoding"), "aes128gcm");
        assert_eq!(request.header("ttl"), "0");
        let expected = json!({
            "title": "New mention",
            "body": "hey @[bob]",
            "kind": "mention",
            "document_id": "d-1",
        });
        assert_eq!(decrypt(&request.body), expected);
        let claims = read_authorization(&request);
        assert_eq!(
            (&claims["sub"], &claims["aud"]),
            (&json!(SUBJECT), &json!(server.url))
        );
        let lifetime = claims["exp"].as_i64().unwrap() - Utc::now().timestamp();
        assert!((43_100..=43_200).contains(&lifetime));
    }
}

#[tokio::test]
async fn channel_prunes_an_expired_subscription_and_continues() {
    let server = push_service().await;
    assert_eq!(deliver(&server, &["/gone", "/live"]).await, ["/live"]);
    assert!(paths(&server).contains(&"/live".to_owned()));
}

#[tokio::test]
async fn channel_swallows_other_errors_without_pruning() {
    let server = push_service().await;
    let mut left = deliver(&server, &["/flaky", "/ok"]).await;
    left.sort();
    assert_eq!(left, ["/flaky", "/ok"]);
    assert_eq!(paths(&server).len(), 2);
}

#[tokio::test]
async fn channel_title_falls_back_for_unknown_kind() {
    let server = push_service().await;
    let subscriptions = Arc::new(MemoryPushSubscriptions::default());
    subscriptions.add(&subscription(&server.url)).await.unwrap();
    let channel = WebPush {
        subscriptions,
        key: VapidKey::new(&BASE64.encode(server_key().to_bytes())).unwrap(),
        subject: SUBJECT.into(),
        http: http(),
    };
    let mut weird = notification("weird");
    weird.document_id = None;
    channel.send(&weird, None).await.unwrap();
    let message = decrypt(&server.request().body);
    assert_eq!(message["title"], "Notification");
    assert_eq!(message["document_id"], Value::Null);
}

/// The formats that existing deployments can have in their settings.
#[test]
fn vapid_keys_are_read_in_every_supported_format() {
    let key = server_key();
    let pkcs8 = key.to_pkcs8_der().unwrap();
    let sec1 = key.to_sec1_der().unwrap();
    let pem = key.to_pkcs8_pem(LineEnding::LF).unwrap();
    let file = std::env::temp_dir().join(format!("cyberarche-vapid-{}.pem", std::process::id()));
    std::fs::write(&file, pem.as_bytes()).unwrap();
    let formats = [
        BASE64.encode(key.to_bytes()),
        format!("{}=\n", BASE64.encode(key.to_bytes())),
        BASE64.encode(pkcs8.as_bytes()),
        BASE64.encode(&*sec1),
        file.to_str().unwrap().to_owned(),
    ];
    for format in formats {
        assert!(VapidKey::new(&format).is_ok(), "{format}");
    }
    std::fs::remove_file(file).unwrap();
    for invalid in ["", "priv", "not/a/file.pem", &BASE64.encode([0; 32])] {
        assert!(VapidKey::new(invalid).is_err(), "{invalid}");
    }
}
