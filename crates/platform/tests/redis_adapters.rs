#![allow(clippy::unwrap_used)]

mod support;

use async_trait::async_trait;
use cyberarche_application::jobs::{JobHandler, JobRunner};
use cyberarche_application::ports::bus::{PeerBus, SUBSCRIPTION_CAPACITY, Subscription};
use cyberarche_application::ports::queue::{QueuedJob, TaskQueue};
use cyberarche_application::{AppError, AppResult};
use cyberarche_platform::{RedisBus, RedisClient, RedisTaskQueue};
use futures_util::StreamExt;
use redis::AsyncCommands;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use support::{Proxy, redis, unique};
use tokio::sync::mpsc;
use tokio::time::timeout;

const SHORT: Duration = Duration::from_millis(100);
const SOON: Duration = Duration::from_secs(5);

fn queue() -> Option<RedisTaskQueue> {
    Some(RedisTaskQueue::with_key(redis()?, &unique("jobs")))
}

/// A plain connection, to look at the server from outside.
async fn server() -> redis::aio::MultiplexedConnection {
    let url = std::env::var("TEST_REDIS_URL").unwrap();
    let client = redis::Client::open(url).unwrap();
    client.get_multiplexed_async_connection().await.unwrap()
}

// Queue

#[tokio::test]
async fn enqueue_then_dequeue_roundtrips_the_job() {
    let Some(queue) = queue() else { return };
    let payload = json!({"n": 1, "name": "relatório.pdf", "nested": {"a": [1.5, null]}});
    let id = queue.enqueue("demo.job", payload.clone()).await.unwrap();
    let job = queue.dequeue(SOON).await.unwrap();
    let kind = "demo.job".to_owned();
    assert_eq!(job, Some(QueuedJob { id, kind, payload }));
}

#[tokio::test]
async fn enqueue_returns_unique_ids_and_dequeues_fifo() {
    let Some(queue) = queue() else { return };
    let first = queue.enqueue("demo.job", json!({"seq": 1})).await.unwrap();
    let second = queue.enqueue("demo.job", json!({"seq": 2})).await.unwrap();
    assert_ne!(first, second);
    for id in [first, second] {
        assert_eq!(queue.dequeue(SOON).await.unwrap().unwrap().id, id);
    }
}

/// Python workers read the same list during a cut-over.
#[tokio::test]
async fn enqueue_writes_json_to_the_configured_key() {
    let Some(client) = redis() else { return };
    let (key, other) = (unique("jobs"), unique("other"));
    let queue = RedisTaskQueue::with_key(client.clone(), &key);
    let id = queue.enqueue("demo.job", json!({"n": 1})).await.unwrap();
    let empty = RedisTaskQueue::with_key(client, &other);
    assert_eq!(empty.dequeue(SHORT).await.unwrap(), None);

    let mut server = server().await;
    let stored: Vec<String> = server.lrange(&key, 0, -1).await.unwrap();
    let [stored] = stored.as_slice() else {
        panic!("one job expected: {stored:?}")
    };
    let stored: Value = serde_json::from_str(stored).unwrap();
    assert_eq!(
        stored,
        json!({"id": id, "type": "demo.job", "payload": {"n": 1}})
    );
    let _: () = server.del(&key).await.unwrap();
}

#[tokio::test]
async fn dequeue_on_empty_list_returns_none() {
    let Some(queue) = queue() else { return };
    assert_eq!(queue.dequeue(SHORT).await.unwrap(), None);
}

/// The client library gives up on slow answers, which once crashed the workers
/// whenever the queue was idle for longer.
#[tokio::test]
async fn idle_poll_returns_none_instead_of_raising() {
    let Some(queue) = queue() else { return };
    let start = Instant::now();
    assert_eq!(queue.dequeue(Duration::from_secs(5)).await.unwrap(), None);
    assert!(start.elapsed() >= Duration::from_secs(5));
}

#[tokio::test]
async fn run_once_on_idle_queue_reports_no_work() {
    let Some(queue) = queue() else { return };
    assert!(
        !JobRunner::new(Arc::new(queue))
            .run_once(SHORT)
            .await
            .unwrap()
    );
}

/// Fails twice before it delivers a job.
#[derive(Default)]
struct RecoveringQueue(AtomicUsize);

#[async_trait]
impl TaskQueue for RecoveringQueue {
    async fn enqueue(&self, _kind: &str, _payload: Value) -> AppResult<String> {
        Err(AppError::validation("not used"))
    }

    async fn dequeue(&self, _timeout: Duration) -> AppResult<Option<QueuedJob>> {
        match self.0.fetch_add(1, Ordering::SeqCst) {
            0 | 1 => Err(AppError::upstream(503, "broker went away")),
            2 => Ok(Some(QueuedJob {
                id: "job-1".into(),
                kind: "demo.job".into(),
                payload: Value::Null,
            })),
            _ => std::future::pending().await,
        }
    }
}

struct Report(mpsc::UnboundedSender<()>);

#[async_trait]
impl JobHandler for Report {
    async fn run(&self, _payload: &Value) -> AppResult<()> {
        self.0.send(()).unwrap();
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn run_forever_survives_a_broker_failure() {
    let (sender, mut handled) = mpsc::unbounded_channel();
    let mut runner = JobRunner::new(Arc::new(RecoveringQueue::default()));
    runner.register("demo.job", Arc::new(Report(sender)));
    tokio::select! {
        () = runner.run_forever() => {}
        done = handled.recv() => assert_eq!(done, Some(())),
    }
}

#[tokio::test]
async fn an_unreachable_server_is_an_error() {
    let client = RedisClient::new("redis://127.0.0.1:1").unwrap();
    let queue = RedisTaskQueue::new(client.clone());
    assert!(queue.dequeue(SHORT).await.is_err());
    assert!(queue.enqueue("demo.job", Value::Null).await.is_err());
    let bus = RedisBus(client);
    assert!(bus.subscribe("doc:1").await.is_err());
    assert!(bus.publish("doc:1", b"x").await.is_err());
    assert!(RedisClient::new("not a url").is_err());
}

#[tokio::test]
async fn commands_survive_a_closed_connection() {
    let Some(proxy) = Proxy::start().await else {
        return;
    };
    let queue = RedisTaskQueue::with_key(proxy.client(), &unique("jobs"));
    queue.enqueue("demo.job", json!(1)).await.unwrap();
    proxy.cut();
    queue.enqueue("demo.job", json!(2)).await.unwrap();
    for expected in [1, 2] {
        let job = queue.dequeue(SOON).await.unwrap().unwrap();
        assert_eq!(job.payload, json!(expected));
    }
}

#[tokio::test]
async fn waiting_for_jobs_recovers_from_a_lost_connection() {
    let Some(proxy) = Proxy::start().await else {
        return;
    };
    let queue = RedisTaskQueue::with_key(proxy.client(), &unique("jobs"));
    let cut = async {
        tokio::time::sleep(SHORT).await;
        proxy.cut();
    };
    let (lost, ()) = tokio::join!(queue.dequeue(SOON), cut);
    assert!(lost.is_err());
    queue.enqueue("demo.job", json!(1)).await.unwrap();
    assert!(queue.dequeue(SOON).await.unwrap().is_some());
}

// Bus

async fn next(messages: &mut Subscription) -> Vec<u8> {
    let message = timeout(SOON, messages.recv()).await;
    message
        .expect("a message in time")
        .expect("an open subscription")
        .to_vec()
}

async fn subscribers(channel: &str) -> usize {
    let mut command = redis::cmd("PUBSUB");
    command.arg("NUMSUB").arg(channel);
    let (_, count): (String, usize) = command.query_async(&mut server().await).await.unwrap();
    count
}

async fn wait_for_no_subscribers(channel: &str) {
    let gone = async {
        while subscribers(channel).await > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(SOON, gone)
        .await
        .expect("the subscription should end");
}

#[tokio::test]
async fn bus_publish_delegates_to_redis_publish() {
    let Some(client) = redis() else { return };
    let channel = unique("doc");
    let url = std::env::var("TEST_REDIS_URL").unwrap();
    let mut outside = redis::Client::open(url)
        .unwrap()
        .get_async_pubsub()
        .await
        .unwrap();
    outside.subscribe(&channel).await.unwrap();
    RedisBus(client)
        .publish(&channel, b"\x00update")
        .await
        .unwrap();
    let message = timeout(SOON, outside.on_message().next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(message.get_payload_bytes(), b"\x00update");
}

#[tokio::test]
async fn bus_subscribe_delivers_published_bytes_to_handler() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    let every_byte: Vec<u8> = (0..=255).collect();
    bus.publish(&channel, &every_byte).await.unwrap();
    assert_eq!(next(&mut messages).await, every_byte);
}

#[tokio::test]
async fn bus_reader_skips_non_message_entries() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    // The confirmation of the subscription has arrived, but is no message.
    tokio::time::sleep(SHORT).await;
    assert!(messages.try_recv().is_err());
    bus.publish(&channel, b"real").await.unwrap();
    assert_eq!(next(&mut messages).await, b"real");
}

#[tokio::test]
async fn bus_encodes_str_payloads_to_bytes() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    let _: usize = server().await.publish(&channel, "texto").await.unwrap();
    assert_eq!(next(&mut messages).await, b"texto");
}

#[tokio::test]
async fn bus_delivers_multiple_messages_in_order() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    for number in 0..200_u8 {
        bus.publish(&channel, &[number]).await.unwrap();
    }
    for number in 0..200_u8 {
        assert_eq!(next(&mut messages).await, [number]);
    }
}

#[tokio::test]
async fn bus_subscribe_registers_the_channel() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let _messages = bus.subscribe(&channel).await.unwrap();
    assert_eq!(subscribers(&channel).await, 1);
}

#[tokio::test]
async fn bus_unsubscribe_stops_delivery_and_closes_pubsub() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    bus.publish(&channel, b"before").await.unwrap();
    assert_eq!(next(&mut messages).await, b"before");
    drop(messages);
    wait_for_no_subscribers(&channel).await;
    bus.publish(&channel, b"after").await.unwrap();
}

/// Without any further message, which would wake the reader up.
#[tokio::test]
async fn bus_unsubscribe_cancels_the_reader_task() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    drop(bus.subscribe(&channel).await.unwrap());
    wait_for_no_subscribers(&channel).await;
}

#[tokio::test]
async fn bus_independent_subscriptions_per_channel() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let (a, b) = (unique("a"), unique("b"));
    let mut messages_a = bus.subscribe(&a).await.unwrap();
    let mut messages_b = bus.subscribe(&b).await.unwrap();
    bus.publish(&a, b"for-a").await.unwrap();
    assert_eq!(next(&mut messages_a).await, b"for-a");
    tokio::time::sleep(SHORT).await;
    assert!(messages_b.try_recv().is_err());
}

#[tokio::test]
async fn a_lost_connection_ends_the_subscription() {
    let Some(proxy) = Proxy::start().await else {
        return;
    };
    let mut messages = RedisBus(proxy.client())
        .subscribe(&unique("doc"))
        .await
        .unwrap();
    proxy.cut();
    let message = timeout(SOON, messages.recv())
        .await
        .expect("an end in time");
    assert_eq!(message, None);
}

#[tokio::test]
async fn a_subscriber_too_far_behind_is_dropped() {
    let Some(bus) = redis().map(RedisBus) else {
        return;
    };
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    for _ in 0..=SUBSCRIPTION_CAPACITY {
        bus.publish(&channel, b"x").await.unwrap();
    }
    wait_for_no_subscribers(&channel).await;
    let mut received = 0;
    while messages.recv().await.is_some() {
        received += 1;
    }
    assert_eq!(received, SUBSCRIPTION_CAPACITY);
}

#[tokio::test]
async fn live_redis_queue_and_bus_roundtrip() {
    let Some(client) = redis() else { return };
    let queue = RedisTaskQueue::with_key(client.clone(), &unique("jobs"));
    let bus = RedisBus(client);
    let channel = unique("doc");
    let mut messages = bus.subscribe(&channel).await.unwrap();
    let (waiting, published, id) = tokio::join!(
        queue.dequeue(SOON),
        bus.publish(&channel, b"\x00update"),
        queue.enqueue("demo.job", json!({"n": 1})),
    );
    published.unwrap();
    assert_eq!(waiting.unwrap().unwrap().id, id.unwrap());
    assert_eq!(next(&mut messages).await, b"\x00update");
}
