//! Live frames between replicas, so editors on different instances see each
//! other's edits at once.

use crate::error::AppResult;
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::mpsc;

/// How many messages may wait for a subscriber.
pub const SUBSCRIPTION_CAPACITY: usize = 1024;

/// Messages of one channel, the subscriber's own included. Dropping it ends the
/// subscription. It closes when the subscriber falls too far behind or the bus is
/// lost, and the subscriber must then read the current state again.
pub type Subscription = mpsc::Receiver<Arc<[u8]>>;

#[async_trait]
pub trait PeerBus: Send + Sync {
    async fn publish(&self, channel: &str, message: &[u8]) -> AppResult<()>;
    async fn subscribe(&self, channel: &str) -> AppResult<Subscription>;
}
