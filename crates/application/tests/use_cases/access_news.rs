//! How processes tell each other of changed access, and when they remember decisions
//! (relationship-permissions spec).

use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::authz::{AccessListener, AccessNews};
use cyberarche_application::memory::MemoryBus;
use cyberarche_application::ports::bus::{PeerBus, Subscription};
use cyberarche_domain::ids::WorkspaceId;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};

const WORKING: u8 = 0;
const FAILING: u8 = 1;
const HANGING: u8 = 2;

/// A bus that can be broken.
#[derive(Default)]
pub struct UnreliableBus {
    inner: MemoryBus,
    state: AtomicU8,
    /// What ends the subscriptions.
    open: parking_lot::Mutex<Vec<mpsc::Sender<()>>>,
}

impl UnreliableBus {
    async fn check(&self) -> AppResult<()> {
        match self.state.load(Ordering::SeqCst) {
            WORKING => Ok(()),
            FAILING => Err(anyhow::anyhow!("the bus is down").into()),
            _ => std::future::pending().await,
        }
    }

    /// Ends the subscriptions as well, unless it works again.
    pub fn turn(&self, state: u8) {
        self.state.store(state, Ordering::SeqCst);
        self.open.lock().clear();
    }
}

#[async_trait]
impl PeerBus for UnreliableBus {
    async fn publish(&self, channel: &str, message: &[u8]) -> AppResult<()> {
        self.check().await?;
        self.inner.publish(channel, message).await
    }

    async fn subscribe(&self, channel: &str) -> AppResult<Subscription> {
        self.check().await?;
        let mut messages = self.inner.subscribe(channel).await?;
        let (sender, receiver) = mpsc::channel(16);
        let (open, mut closed) = mpsc::channel(1);
        self.open.lock().push(open);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    message = messages.recv() => sender.send(message.unwrap()).await.unwrap(),
                    _ = closed.recv() => return,
                }
            }
        });
        Ok(receiver)
    }
}

async fn hears(listener: &mut AccessListener, workspace: &str) -> bool {
    let workspace = WorkspaceId::from(workspace);
    let heard = listener.changed(&workspace);
    timeout(Duration::from_millis(10), heard).await.is_ok()
}

fn follow(news: &Arc<AccessNews>) {
    let news = news.clone();
    tokio::spawn(async move { news.follow().await });
}

fn two_processes(bus: &Arc<UnreliableBus>) -> [Arc<AccessNews>; 2] {
    ["here", "there"].map(|name| {
        let news = Arc::new(AccessNews::new(name.into(), bus.clone()));
        follow(&news);
        news
    })
}

#[tokio::test(start_paused = true)]
async fn a_change_is_told_once_to_every_process_and_for_each_of_its_workspaces() {
    let [here, there] = two_processes(&Arc::default());
    sleep(Duration::from_millis(1)).await;
    let mut listeners = [here.listen(), there.listen()];
    here.publish(&["one".into(), "two".into()]).await;
    for listener in &mut listeners {
        assert!(hears(listener, "two").await);
        assert!(!hears(listener, "two").await, "a second time");
    }
    here.publish(&["one".into()]).await;
    for listener in &mut listeners {
        assert!(!hears(listener, "two").await, "another workspace");
    }
    here.publish(&["two".into()]).await;
    for listener in &mut listeners {
        listener.skip_past();
    }
    // The other process may hear of it after that.
    assert!(!hears(&mut listeners[0], "two").await);
}

/// The process itself knows in any case, and the request goes on.
#[tokio::test(start_paused = true)]
async fn a_broken_bus_neither_fails_nor_holds_up_a_change() {
    for (state, waited) in [(FAILING, 0), (HANGING, 1_000)] {
        let bus = Arc::<UnreliableBus>::default();
        let [here, _] = two_processes(&bus);
        let mut listener = here.listen();
        bus.turn(state);
        let started = Instant::now();
        here.publish(&["one".into()]).await;
        assert_eq!(started.elapsed().as_millis(), waited);
        assert!(hears(&mut listener, "one").await);
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_subscription_is_made_again() {
    let bus = Arc::<UnreliableBus>::default();
    let [here, there] = two_processes(&bus);
    sleep(Duration::from_millis(1)).await;
    let mut listener = there.listen();
    for state in [FAILING, HANGING] {
        bus.turn(state);
        sleep(Duration::from_secs(5)).await;
        bus.turn(WORKING);
        sleep(Duration::from_secs(12)).await;
        here.publish(&["one".into()]).await;
        assert!(hears(&mut listener, "one").await);
    }
}

/// Another version may say more or something else.
#[tokio::test(start_paused = true)]
async fn news_that_cannot_be_read_does_no_harm() {
    let bus = Arc::<UnreliableBus>::default();
    let [here, there] = two_processes(&bus);
    sleep(Duration::from_millis(1)).await;
    let mut listener = there.listen();
    for message in ["", "[]", r#"{"process": "x"}"#, r#"{"workspaces": [1]}"#] {
        let channel = "cyberarche:access_changed";
        bus.publish(channel, message.as_bytes()).await.unwrap();
    }
    here.publish(&["one".into()]).await;
    assert!(hears(&mut listener, "one").await);
}
