use crate::world::*;
use chrono::Duration;
use cyberarche_application::memory::{FixedClock, MemoryApiKeys, SequentialIds, StaticTokens};
use cyberarche_application::ports::api_keys::ApiKeyRepository;
use cyberarche_application::ports::identity::{Claims, TokenVerifier};
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::api_keys::{
    ApiKeyUseCases, CompositeTokenVerifier, CreatedApiKey,
};
use cyberarche_domain::api_keys::{KEY_PREFIX, hash_secret};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

struct Keys {
    clock: Arc<FixedClock>,
    rows: Arc<MemoryApiKeys>,
    cases: ApiKeyUseCases,
    verifier: CompositeTokenVerifier,
}

impl Default for Keys {
    fn default() -> Self {
        let clock = Arc::new(FixedClock::default());
        let rows = Arc::new(MemoryApiKeys::default());
        let bob = Claims {
            subject: "bob".to_owned(),
            tenant_id: "globex".to_owned(),
            email: None,
            scopes: BTreeSet::new(),
            is_service: false,
        };
        let inner = StaticTokens(HashMap::from([("jwt-ish".to_owned(), bob)]));
        Self {
            cases: ApiKeyUseCases {
                keys: rows.clone(),
                clock: clock.clone(),
                ids: Arc::new(SequentialIds::default()),
            },
            verifier: CompositeTokenVerifier {
                keys: rows.clone(),
                inner: Arc::new(inner),
                clock: clock.clone(),
            },
            clock,
            rows,
        }
    }
}

impl Keys {
    async fn create(&self, name: &str) -> CreatedApiKey {
        self.cases.create(&alice(), name, None).await.unwrap()
    }
}

#[tokio::test]
async fn create_returns_secret_once_and_stores_only_the_hash() {
    let keys = Keys::default();
    let created = keys.create(" Claude Desktop ").await;
    assert!(created.secret.starts_with(KEY_PREFIX));
    assert_eq!(created.key.secret_hash, hash_secret(&created.secret));
    assert!(!format!("{:?}", keys.rows).contains(&created.secret));
    let listed = keys.cases.list(&alice()).await.unwrap();
    assert_eq!(listed, [created.key]);
    assert_eq!(listed[0].name, "Claude Desktop");
    assert!(listed[0].prefix.ends_with('…'));
    assert_fails!(
        keys.cases.create(&alice(), "  ", None).await.map(|_| ()),
        ValidationFailed
    );
}

#[tokio::test]
async fn key_authenticates_as_its_owner() {
    let keys = Keys::default();
    let created = keys.create("ChatGPT").await;
    let claims = keys.verifier.verify(&created.secret).await.unwrap();
    assert_eq!(
        (claims.subject.as_str(), claims.tenant_id.as_str()),
        ("alice", "acme")
    );
    assert!(!claims.is_service);
}

#[tokio::test]
async fn wrong_or_unknown_key_is_rejected() {
    let keys = Keys::default();
    keys.create("k").await;
    let result = keys.verifier.verify("cak_definitely-not-a-real-key").await;
    assert_fails!(result, NotAuthenticated);
}

#[tokio::test]
async fn revoked_key_is_rejected_immediately() {
    let keys = Keys::default();
    let created = keys.create("leaky").await;
    keys.verifier.verify(&created.secret).await.unwrap();
    keys.cases.revoke(&alice(), &created.key.id).await.unwrap();
    assert_fails!(
        keys.verifier.verify(&created.secret).await,
        NotAuthenticated
    );
}

#[tokio::test]
async fn expired_key_is_rejected() {
    let keys = Keys::default();
    let expiry = keys.clock.now() + Duration::hours(1);
    let created = keys
        .cases
        .create(&alice(), "temp", Some(expiry))
        .await
        .unwrap();
    keys.verifier.verify(&created.secret).await.unwrap();
    keys.clock.tick(2 * 3600);
    assert_fails!(
        keys.verifier.verify(&created.secret).await,
        NotAuthenticated
    );
}

#[tokio::test]
async fn last_used_is_tracked() {
    let keys = Keys::default();
    let created = keys.create("tracked").await;
    assert_eq!(created.key.last_used_at, None);
    keys.clock.tick(60);
    keys.verifier.verify(&created.secret).await.unwrap();
    let stored = keys
        .rows
        .get(&alice().user_id, &created.key.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.last_used_at, Some(keys.clock.now()));
}

#[tokio::test]
async fn non_key_tokens_fall_through_to_the_inner_verifier() {
    let claims = Keys::default().verifier.verify("jwt-ish").await.unwrap();
    assert_eq!(claims.subject, "bob");
}

#[tokio::test]
async fn users_cannot_revoke_each_others_keys() {
    let keys = Keys::default();
    let created = keys.create("mine").await;
    let result = keys
        .cases
        .revoke(&caller("mallory", "acme"), &created.key.id)
        .await;
    assert_fails!(result, NotFound);
}
