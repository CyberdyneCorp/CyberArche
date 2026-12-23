#![allow(dead_code, reason = "each test binary uses a part of this module")]

use cyberarche_platform::RedisClient;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use uuid::Uuid;

/// The address in `TEST_REDIS_URL`. Without one these tests are skipped, except
/// in CI, where that would hide a missing service.
fn url() -> Option<String> {
    let url = std::env::var("TEST_REDIS_URL").ok();
    if url.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "TEST_REDIS_URL is not set"
        );
        eprintln!("skipped: TEST_REDIS_URL is not set");
    }
    url
}

pub fn redis() -> Option<RedisClient> {
    Some(RedisClient::new(&url()?).unwrap())
}

/// A key or channel that no other test uses.
pub fn unique(name: &str) -> String {
    format!("cyberarche:test:{}:{name}", Uuid::new_v4().simple())
}

/// A way to the server on which connections can be cut.
pub struct Proxy {
    port: u16,
    cuts: watch::Sender<()>,
}

impl Proxy {
    pub async fn start() -> Option<Self> {
        let url = url()?;
        let server = url
            .trim_start_matches("redis://")
            .split('/')
            .next()
            .unwrap();
        let server = server.rsplit('@').next().unwrap().to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cuts = watch::Sender::new(());
        let subscribed = cuts.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let mut cut = subscribed.subscribe();
                let mut upstream = TcpStream::connect(&server).await.unwrap();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = copy_bidirectional(&mut client, &mut upstream) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        Some(Self { port, cuts })
    }

    pub fn client(&self) -> RedisClient {
        RedisClient::new(&format!("redis://127.0.0.1:{}", self.port)).unwrap()
    }

    pub fn cut(&self) {
        self.cuts.send_replace(());
    }
}
