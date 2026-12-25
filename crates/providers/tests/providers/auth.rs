//! auth-integration spec: signing keys, expiry, tenants, introspection, service
//! tokens and policy decisions.

use crate::support::{DOWN, Server, http, json};
use chrono::Utc;
use cyberarche_application::AppResult;
use cyberarche_application::ports::identity::{
    Authorization, Claims, ServiceTokens, TokenVerifier,
};
use cyberarche_domain::DomainError;
use cyberarche_providers::{
    AuthConfig, IamAuthorization, JwksTokenVerifier, SharedCredentials, StaticToken,
};
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};
use std::sync::Arc;

const KEY_ID: &str = "test-key-1";
const ISSUER: &str = "cyberdyne-auth";
const SIGNING_KEY: &[u8] = include_bytes!("fixtures/signing-key.pem");
const OTHER_KEY: &[u8] = include_bytes!("fixtures/other-key.pem");

/// The identity provider, which publishes the signing key.
struct Provider {
    server: Server,
    config: AuthConfig,
}

impl Provider {
    async fn start() -> Self {
        Self::with_answers(json!({}), json!({"active": false})).await
    }

    async fn with_answers(token: Value, introspection: Value) -> Self {
        let key = EncodingKey::from_rsa_pem(SIGNING_KEY).unwrap();
        let mut key = json!(Jwk::from_encoding_key(&key, Algorithm::RS256).unwrap());
        key["kid"] = json!(KEY_ID);
        let unusable = json!({"kid": "ec", "kty": "EC", "crv": "P-256", "x": "AA", "y": "AA"});
        let server = Server::start(move |request| match request.path.as_str() {
            "/.well-known/jwks.json" => json(200, json!({"keys": [unusable, key]})),
            "/api/v1/auth/oauth2/token" => json(200, token.clone()),
            "/api/v1/auth/introspect" => json(200, introspection.clone()),
            _ => json(404, json!({})),
        });
        let server = server.await;
        let config = AuthConfig {
            base_url: server.url.clone(),
            client_id: "cyberarche".into(),
            client_secret: "s3cret".into(),
            issuer: Some(ISSUER.into()),
            ..AuthConfig::default()
        };
        Self { server, config }
    }

    fn verifier(&self) -> JwksTokenVerifier {
        JwksTokenVerifier::new(&self.config, http(), None).unwrap()
    }

    async fn verify(&self, token: &str) -> AppResult<Claims> {
        self.verifier().verify(token).await
    }

    fn calls(&self, path: &str) -> usize {
        let requests = self.server.requests();
        requests
            .iter()
            .filter(|request| request.path == path)
            .count()
    }
}

/// Valid claims, changed by `changes`; null removes a claim.
fn claims(changes: Value) -> Value {
    let expiry = Utc::now().timestamp() + 300;
    let mut claims = json!({"sub": "user-1", "iss": ISSUER, "exp": expiry});
    for (name, value) in changes.as_object().unwrap() {
        claims[name] = value.clone();
    }
    let claims = claims.as_object().unwrap().clone();
    claims
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .collect()
}

fn sign_with(key: &[u8], key_id: Option<&str>, changes: Value) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = key_id.map(str::to_owned);
    let key = EncodingKey::from_rsa_pem(key).unwrap();
    encode(&header, &claims(changes), &key).unwrap()
}

fn sign(changes: Value) -> String {
    sign_with(SIGNING_KEY, Some(KEY_ID), changes)
}

fn assert_refused(result: AppResult<Claims>) {
    let error = result.unwrap_err();
    let is_refusal = matches!(error.domain(), Some(DomainError::NotAuthenticated(_)));
    assert!(is_refusal, "{error:?}");
}

#[tokio::test]
async fn valid_jwt_yields_claims_with_tenant_from_org_claim() {
    let provider = Provider::start().await;
    let token = sign(json!({"org_id": "acme", "email": "u@acme.test", "scope": "a b"}));
    let claims = provider.verify(&token).await.unwrap();
    let expected = Claims {
        subject: "user-1".into(),
        tenant_id: "acme".into(),
        email: Some("u@acme.test".into()),
        scopes: ["a".to_owned(), "b".to_owned()].into(),
        is_service: false,
    };
    assert_eq!(claims, expected);
}

#[tokio::test]
async fn missing_org_claim_falls_back_to_personal_tenant() {
    let provider = Provider::start().await;
    for no_org in [
        json!({}),
        json!({"org_id": ""}),
        json!({"org": {"id": null}}),
    ] {
        let claims = provider.verify(&sign(no_org)).await.unwrap();
        assert_eq!(claims.tenant_id, claims.subject);
    }
}

#[tokio::test]
async fn nested_org_object_claim_yields_the_org_id_tenant() {
    let provider = Provider::start().await;
    let token = sign(json!({"org": {"id": "org-uuid-1", "short_name": "Cyberdyne"}}));
    assert_eq!(
        provider.verify(&token).await.unwrap().tenant_id,
        "org-uuid-1"
    );
}

#[tokio::test]
async fn flat_org_id_claim_wins_over_the_nested_org_object() {
    let provider = Provider::start().await;
    let token = sign(json!({"org_id": "flat-org", "org": {"id": "nested-org"}}));
    assert_eq!(provider.verify(&token).await.unwrap().tenant_id, "flat-org");
}

#[tokio::test]
async fn dotted_tenant_claim_path_resolves_nested_values() {
    let mut provider = Provider::start().await;
    provider.config.tenant_claim = "account.team.id".into();
    let token = sign(json!({"account": {"team": {"id": "team-2"}}, "org": {"id": "o"}}));
    assert_eq!(provider.verify(&token).await.unwrap().tenant_id, "team-2");
    // The claim may also be the object itself.
    provider.config.tenant_claim = "account.team".into();
    assert_eq!(provider.verify(&token).await.unwrap().tenant_id, "team-2");
}

#[tokio::test]
async fn expired_jwt_is_rejected() {
    let provider = Provider::start().await;
    // No leeway: one second is enough.
    let expired = sign(json!({"exp": Utc::now().timestamp() - 1}));
    assert_refused(provider.verify(&expired).await);
}

#[tokio::test]
async fn a_token_from_the_future_is_rejected() {
    let provider = Provider::start().await;
    let later = Utc::now().timestamp() + 100;
    for claim in ["nbf", "iat"] {
        assert_refused(provider.verify(&sign(json!({claim: later}))).await);
        assert!(
            provider
                .verify(&sign(json!({claim: later - 100})))
                .await
                .is_ok()
        );
    }
}

#[tokio::test]
async fn bad_signature_is_rejected() {
    let provider = Provider::start().await;
    let token = sign_with(OTHER_KEY, Some(KEY_ID), json!({}));
    assert_refused(provider.verify(&token).await);
}

#[tokio::test]
async fn a_token_without_key_id_uses_the_first_usable_key() {
    let provider = Provider::start().await;
    assert!(
        provider
            .verify(&sign_with(SIGNING_KEY, None, json!({})))
            .await
            .is_ok()
    );
    assert_refused(
        provider
            .verify(&sign_with(OTHER_KEY, None, json!({})))
            .await,
    );
}

#[tokio::test]
async fn the_audience_is_checked_when_configured() {
    let mut provider = Provider::start().await;
    let token = sign(json!({"aud": "other"}));
    assert!(provider.verify(&token).await.is_ok());
    provider.config.audience = Some("cyberarche".into());
    assert_refused(provider.verify(&token).await);
    assert_refused(provider.verify(&sign(json!({}))).await);
    let token = sign(json!({"aud": ["other", "cyberarche"]}));
    assert!(provider.verify(&token).await.is_ok());
}

#[tokio::test]
async fn opaque_token_uses_introspection() {
    let token = json!({"access_token": "svc-token", "expires_in": 300});
    let introspection = json!({"active": true, "sub": "svc-user", "scope": "docs.read"});
    let provider = Provider::with_answers(token, introspection).await;
    let credentials = Arc::new(SharedCredentials::new(&provider.config, http()).unwrap());
    let verifier = JwksTokenVerifier::new(&provider.config, http(), Some(credentials)).unwrap();

    let claims = verifier.verify("opaque-token-no-dots").await.unwrap();
    assert_eq!(claims.subject, "svc-user");
    assert!(claims.scopes.contains("docs.read"));
    let requests = provider.server.requests();
    assert_eq!(requests[1].header("authorization"), "Bearer svc-token");
    assert_eq!(requests[1].form()["token"], "opaque-token-no-dots");
}

#[tokio::test]
async fn inactive_or_unverifiable_opaque_tokens_are_rejected() {
    let provider = Provider::start().await;
    assert_refused(provider.verify("opaque").await);
    let token = Arc::new(StaticToken("svc-token".into()));
    let verifier = JwksTokenVerifier::new(&provider.config, http(), Some(token)).unwrap();
    assert_refused(verifier.verify("opaque").await);
}

#[tokio::test]
async fn client_credentials_token_is_cached() {
    let token = json!({"access_token": "svc-token", "expires_in": 3600});
    let provider = Provider::with_answers(token, json!({})).await;
    let credentials = SharedCredentials::new(&provider.config, http()).unwrap();
    for _ in 0..2 {
        assert_eq!(credentials.service_token().await.unwrap(), "svc-token");
    }
    let form = provider.server.request().form();
    assert_eq!(form["grant_type"], "client_credentials");
    assert_eq!(
        (&*form["client_id"], &*form["client_secret"]),
        ("cyberarche", "s3cret")
    );
}

#[tokio::test]
async fn a_service_token_is_replaced_shortly_before_it_expires() {
    let token = json!({"access_token": "svc-token", "expires_in": 29});
    let provider = Provider::with_answers(token, json!({})).await;
    let credentials = SharedCredentials::new(&provider.config, http()).unwrap();
    for _ in 0..2 {
        credentials.service_token().await.unwrap();
    }
    assert_eq!(provider.calls("/api/v1/auth/oauth2/token"), 2);
}

/// The identity provider answers like Pyloros: without `scope` a token has all `allowed`.
async fn tokens_of_client(allowed: &'static str) -> (Server, SharedCredentials) {
    let server = Server::start(move |request| {
        let form = request.form();
        let scopes = form.get("scope").map_or(allowed, |scopes| scopes.as_str());
        json(
            200,
            json!({"access_token": scopes, "expires_in": 300, "scope": scopes}),
        )
    });
    let server = server.await;
    let config = AuthConfig {
        base_url: server.url.clone(),
        client_id: "cyberarche".into(),
        client_secret: "s3cret".into(),
        ..AuthConfig::default()
    };
    let credentials = SharedCredentials::new(&config, http()).unwrap();
    (server, credentials)
}

/// The interpreter and RAG get this token, and could change who has access with it.
#[tokio::test]
async fn a_service_token_never_reaches_relationships() {
    let allowed = "directory:read interpreter:execute rebac:check rebac:manage rebac:read";
    let (server, credentials) = tokens_of_client(allowed).await;
    for _ in 0..2 {
        let token = credentials.service_token().await.unwrap();
        assert_eq!(token, "directory:read interpreter:execute");
    }
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn a_client_without_relationships_needs_one_request_for_a_token() {
    let (server, credentials) = tokens_of_client("directory:read").await;
    assert_eq!(credentials.service_token().await.unwrap(), "directory:read");
    assert!(!server.request().form().contains_key("scope"));
}

/// Asking for no scopes would give all of them.
#[tokio::test]
async fn there_is_no_service_token_with_only_relationships() {
    let (server, credentials) = tokens_of_client("rebac:manage rebac:read").await;
    credentials.service_token().await.unwrap_err();
    assert_eq!(server.requests().len(), 1);
}

/// Guards the check of the signature: these would pass without it.
#[tokio::test]
async fn alg_none_token_is_rejected() {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let provider = Provider::start().await;
    for algorithm in ["none", "None", "RS256"] {
        let header = json!({"alg": algorithm, "typ": "JWT", "kid": KEY_ID}).to_string();
        let claims = claims(json!({"sub": "attacker"})).to_string();
        let encode = |part: String| URL_SAFE_NO_PAD.encode(part);
        let unsigned = format!("{}.{}.", encode(header), encode(claims));
        assert_refused(provider.verify(&unsigned).await);
    }
}

/// A symmetric signature must never be checked against the public key.
#[tokio::test]
async fn hs256_token_is_rejected() {
    let provider = Provider::start().await;
    for secret in [b"attacker-chosen-secret", SIGNING_KEY] {
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(KEY_ID.into());
        let key = EncodingKey::from_secret(secret).unwrap();
        let forged = encode(&header, &claims(json!({})), &key).unwrap();
        assert_refused(provider.verify(&forged).await);
    }
}

#[tokio::test]
async fn wrong_issuer_is_rejected() {
    let provider = Provider::start().await;
    assert_refused(provider.verify(&sign(json!({"iss": "evil-issuer"}))).await);
}

#[tokio::test]
async fn missing_issuer_is_rejected() {
    let provider = Provider::start().await;
    assert_refused(provider.verify(&sign(json!({"iss": null}))).await);
}

#[tokio::test]
async fn missing_exp_is_rejected() {
    let provider = Provider::start().await;
    assert_refused(provider.verify(&sign(json!({"exp": null}))).await);
    assert_refused(provider.verify(&sign(json!({"sub": null}))).await);
}

#[tokio::test]
async fn issuer_check_can_be_disabled() {
    let mut provider = Provider::start().await;
    provider.config.issuer = None;
    let token = sign(json!({"sub": "u", "iss": null}));
    assert_eq!(provider.verify(&token).await.unwrap().subject, "u");
}

#[tokio::test]
async fn unknown_kid_does_not_hammer_jwks() {
    let provider = Provider::start().await;
    let verifier = provider.verifier();
    for number in 0..5 {
        let id = format!("random-{number}");
        let token = sign_with(SIGNING_KEY, Some(&id), json!({}));
        assert_refused(verifier.verify(&token).await);
    }
    assert_eq!(provider.calls("/.well-known/jwks.json"), 1);
}

#[tokio::test]
async fn jwks_fetch_error_maps_to_not_authenticated() {
    let server = Server::json(503, json!({})).await;
    for base_url in [&server.url, DOWN] {
        let config = AuthConfig {
            base_url: base_url.to_owned(),
            ..AuthConfig::default()
        };
        let verifier = JwksTokenVerifier::new(&config, http(), None).unwrap();
        assert_refused(verifier.verify(&sign(json!({}))).await);
    }
}

#[tokio::test]
async fn malformed_tokens_are_rejected() {
    let provider = Provider::start().await;
    for token in ["", "a.b.c", "..", "ação.b.c"] {
        assert_refused(provider.verify(token).await);
    }
}

#[tokio::test]
async fn policy_decisions_are_no_unless_clearly_yes() {
    let answers = [
        (200, json!({"allowed": true}), true),
        (200, json!({"allowed": false}), false),
        (200, json!({}), false),
        (403, json!({"allowed": true}), false),
    ];
    for (status, body, expected) in answers {
        let server = Server::json(status, body).await;
        let config = AuthConfig {
            base_url: server.url.clone(),
            ..AuthConfig::default()
        };
        let token = Arc::new(StaticToken("svc-token".into()));
        let iam = IamAuthorization::new(&config, http(), token).unwrap();
        let allowed = iam.evaluate("u1", "docs:read", "doc:1").await.unwrap();
        assert_eq!(allowed, expected);
        let request = server.request();
        assert_eq!(request.path, "/api/v1/admin/iam/evaluate");
        assert_eq!(request.header("authorization"), "Bearer svc-token");
        let question = json!({"user_id": "u1", "action": "docs:read", "resource": "doc:1"});
        assert_eq!(request.json(), question);
    }
}
