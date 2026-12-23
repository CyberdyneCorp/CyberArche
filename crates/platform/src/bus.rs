use crate::RedisClient;
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::bus::{PeerBus, SUBSCRIPTION_CAPACITY, Subscription};
use futures_util::StreamExt;
use redis::aio::PubSub;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Connects the replicas of the API over Redis pub/sub.
pub struct RedisBus(pub RedisClient);

#[async_trait]
impl PeerBus for RedisBus {
    async fn publish(&self, channel: &str, message: &[u8]) -> AppResult<()> {
        self.0
            .run(redis::cmd("PUBLISH").arg(channel).arg(message))
            .await
    }

    async fn subscribe(&self, channel: &str) -> AppResult<Subscription> {
        let mut pubsub = self.0.pubsub().await?;
        let subscribed = pubsub.subscribe(channel).await;
        subscribed.context("cannot subscribe to a Redis channel")?;
        let (sender, receiver) = mpsc::channel(SUBSCRIPTION_CAPACITY);
        tokio::spawn(forward(pubsub, sender));
        Ok(receiver)
    }
}

/// Runs until the subscriber is gone or too far behind, or the connection is
/// lost. Dropping the sender tells the subscriber that messages may be missing.
async fn forward(mut pubsub: PubSub, sender: mpsc::Sender<Arc<[u8]>>) {
    let mut messages = pubsub.on_message();
    loop {
        let message = tokio::select! {
            message = messages.next() => message,
            () = sender.closed() => return,
        };
        let Some(message) = message else {
            tracing::warn!("lost the Redis connection of a subscription");
            return;
        };
        if sender.try_send(message.get_payload_bytes().into()).is_err() {
            tracing::warn!("a bus subscriber is gone or too far behind");
            return;
        }
    }
}
