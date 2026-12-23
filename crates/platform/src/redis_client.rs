use anyhow::Context;
use cyberarche_application::AppResult;
use redis::aio::{ConnectionManager, ConnectionManagerConfig, MultiplexedConnection, PubSub};
use redis::{AsyncConnectionConfig, Client, Cmd, FromRedisValue};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const RECONNECT_ATTEMPTS: usize = 2;

/// Connects on first use. Quick commands share one connection.
#[derive(Clone)]
pub struct RedisClient {
    client: Client,
    shared: ConnectionManager,
}

impl RedisClient {
    /// Fails for an invalid URL only. Needs a Tokio runtime.
    pub fn new(url: &str) -> AppResult<Self> {
        let client = Client::open(url).context("invalid Redis URL")?;
        let config = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(CONNECT_TIMEOUT))
            .set_response_timeout(Some(RESPONSE_TIMEOUT))
            .set_number_of_retries(RECONNECT_ATTEMPTS);
        let shared = ConnectionManager::new_lazy_with_config(client.clone(), config);
        let shared = shared.context("cannot use Redis")?;
        Ok(Self { client, shared })
    }

    /// Runs a command that does not block the server. The shared connection may
    /// have been closed while it was idle, which only shows now, so a command
    /// that lost its connection is sent once more.
    pub(crate) async fn run<T: FromRedisValue>(&self, command: &Cmd) -> AppResult<T> {
        let mut connection = self.shared.clone();
        let mut result = command.query_async(&mut connection).await;
        if matches!(&result, Err(error) if error.is_connection_dropped()) {
            result = command.query_async(&mut connection).await;
        }
        Ok(result.context("Redis command failed")?)
    }

    /// A connection for commands that wait on the server, without a time limit.
    pub(crate) async fn blocking(&self) -> AppResult<MultiplexedConnection> {
        let config = AsyncConnectionConfig::new()
            .set_connection_timeout(Some(CONNECT_TIMEOUT))
            .set_response_timeout(None);
        let connection = self
            .client
            .get_multiplexed_async_connection_with_config(&config);
        Ok(connection.await.context("cannot connect to Redis")?)
    }

    pub(crate) async fn pubsub(&self) -> AppResult<PubSub> {
        let connection = tokio::time::timeout(CONNECT_TIMEOUT, self.client.get_async_pubsub());
        let connection = connection
            .await
            .context("cannot connect to Redis in time")?;
        Ok(connection.context("cannot connect to Redis")?)
    }
}
