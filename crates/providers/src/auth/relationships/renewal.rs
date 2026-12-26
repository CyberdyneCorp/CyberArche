use super::{RelationshipLimits, no_token, unavailable};
use crate::auth::service_tokens::ClientCredentials;
use cyberarche_application::ports::relationships::RelationshipResult;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::time::timeout;

type Outcome = watch::Receiver<Option<RelationshipResult<String>>>;

/// Fetches service tokens, one at a time however many calls need it. A call that stops
/// waiting does not stop the fetching, which may take longer than any check.
pub(super) struct Renewal {
    credentials: Arc<ClientCredentials>,
    limit: Duration,
    /// Between two attempts while the old token still works.
    pause: Duration,
    latest: Mutex<Option<Attempt>>,
}

struct Attempt {
    began: Instant,
    /// Its sender is gone when the attempt is over.
    outcome: Outcome,
}

impl Attempt {
    fn is_running(&self) -> bool {
        self.outcome.has_changed().is_ok()
    }
}

impl Renewal {
    pub fn new(credentials: Arc<ClientCredentials>, limits: &RelationshipLimits) -> Self {
        Self {
            credentials,
            limit: limits.call_timeout,
            pause: limits.pause,
            latest: Mutex::default(),
        }
    }

    pub async fn token(&self) -> RelationshipResult<String> {
        let mut outcome = self.join(Duration::ZERO);
        let token = outcome.wait_for(Option::is_some).await;
        let token = token.ok().and_then(|token| token.clone());
        token.unwrap_or_else(|| Err(unavailable("no service token")))
    }

    /// While the old token still works nobody waits for the new one.
    pub fn begin_early(&self) {
        self.join(self.pause);
    }

    /// The attempt that is running or began less than `pause` ago, or else a new one.
    fn join(&self, pause: Duration) -> Outcome {
        let mut latest = self.latest.lock();
        let joined = latest.as_ref();
        let joined = joined.filter(|it| it.is_running() || it.began.elapsed() < pause);
        if let Some(attempt) = joined {
            return attempt.outcome.clone();
        }
        let (done, outcome) = watch::channel(None);
        *latest = Some(Attempt {
            began: Instant::now(),
            outcome: outcome.clone(),
        });
        let (credentials, limit) = (self.credentials.clone(), self.limit);
        tokio::spawn(async move {
            let token = timeout(limit, credentials.token()).await;
            let token = token.map(|token| token.map_err(no_token));
            done.send_replace(Some(
                token.unwrap_or_else(|_| Err(unavailable("no service token: the time is up"))),
            ));
        });
        outcome
    }
}
