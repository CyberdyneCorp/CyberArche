//! What Pyloros answers besides the normal case, and what the adapter makes of it.
//! No failure may ever look like a denial.

use crate::support::{DOWN, Request, Server, http, json};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipError, RelationshipResult, Relationships,
};
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission, Relationship};
use cyberarche_providers::{
    AuthConfig, ClientCredentials, PylorosRelationships, RelationshipLimits,
};
use serde_json::{Value, json as value};
use std::fmt::Debug;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TOKEN_PATH: &str = "/api/v1/auth/oauth2/token";
const REBAC: &str = "/api/v1/clients/me/rebac";
const USER: &str = "0b9d1f0a-6d0c-4c39-9f0b-0d2f3a4b5c6d";
const SCOPES: &str = "rebac:check rebac:manage rebac:read";

fn adapter(url: &str, limits: RelationshipLimits) -> PylorosRelationships {
    let config = AuthConfig {
        base_url: url.to_owned(),
        client_id: "client".into(),
        client_secret: "secret".into(),
        ..AuthConfig::default()
    };
    let credentials = Arc::new(ClientCredentials::new(&config, http()).unwrap());
    PylorosRelationships::new(&config, http(), credentials, limits).unwrap()
}

/// A Pyloros that gives out the tokens `token-1`, `token-2` and so on, and answers
/// everything else with `answer`.
async fn pyloros(answer: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Server {
    let tokens = AtomicUsize::new(1);
    Server::start(move |request| {
        if request.path != TOKEN_PATH {
            return answer(request);
        }
        let token = format!("token-{}", tokens.fetch_add(1, Ordering::Relaxed));
        let token = value!({"access_token": token, "expires_in": 300, "scope": SCOPES});
        json(200, token)
    })
    .await
}

fn problem(status: u16, detail: &str) -> Response {
    let body = value!({"type": "about:blank", "title": detail, "status": status,
        "detail": detail});
    json(status, body)
}

fn calls(server: &Server, path: &str) -> usize {
    let requests = server.requests();
    requests
        .iter()
        .filter(|request| request.path == path)
        .count()
}

fn document() -> ObjectRef {
    ObjectRef::new(ObjectType::Document, "d")
}

fn checks(count: usize) -> Vec<Check> {
    let check = Check::on(document(), Permission::Read);
    vec![check; count]
}

fn batch(writes: usize) -> RelationshipBatch {
    let user = UserId::from("u");
    let write = Relationship::role(document(), Role::Viewer, &user);
    RelationshipBatch {
        writes: vec![write; writes],
        deletes: vec![],
    }
}

async fn ask(adapter: &PylorosRelationships, count: usize) -> RelationshipResult<Vec<Decision>> {
    adapter.check_bulk(&USER.into(), &checks(count)).await
}

fn assert_unavailable<T: Debug>(result: &RelationshipResult<T>) {
    let is_outage = matches!(result, Err(RelationshipError::Unavailable(_)));
    assert!(is_outage, "{result:?}");
}

/// What every operation of the port makes of one answer.
async fn errors(status: u16, body: Value) -> Vec<RelationshipError> {
    let server = pyloros(move |_| json(status, body.clone())).await;
    let limits = RelationshipLimits {
        failures_in_a_row: 100,
        ..RelationshipLimits::default()
    };
    let adapter = adapter(&server.url, limits);
    vec![
        ask(&adapter, 1).await.unwrap_err(),
        adapter.write(&batch(1)).await.unwrap_err(),
        adapter.of_object(&document()).await.unwrap_err(),
        adapter.read_model().await.unwrap_err(),
        adapter.write_model(access_model()).await.unwrap_err(),
    ]
}

#[tokio::test]
async fn requests_have_the_shapes_and_the_token_that_pyloros_expects() {
    let server = pyloros(|request| match request.path.ends_with("bulk") {
        true => json(200, value!({"results": [{"allowed": true}]})),
        false => StatusCode::NO_CONTENT.into_response(),
    })
    .await;
    let adapter = adapter(&server.url, RelationshipLimits::default());
    assert_eq!(ask(&adapter, 1).await.unwrap(), [Decision::Allowed]);
    let folder = ObjectRef::new(ObjectType::Folder, "f");
    let change = RelationshipBatch {
        deletes: vec![Relationship::parent(document(), folder)],
        ..batch(1)
    };
    adapter.write(&change).await.unwrap();

    let requests = server.requests();
    let [token, check, write] = &requests[..] else {
        panic!("{} requests", requests.len());
    };
    assert_eq!(token.form()["client_id"], "client");
    let expected = value!({"user_id": USER, "checks": [
        {"object": {"type": "document", "id": "d"}, "permission": "read"},
    ]});
    assert_eq!((check.method.as_str(), check.json()), ("POST", expected));
    assert_eq!(check.path, format!("{REBAC}/check/bulk"));
    assert_eq!(check.header("authorization"), "Bearer token-1");
    let object = value!({"type": "document", "id": "d"});
    let expected = value!({
        "writes": [{"object": object, "relation": "viewer",
            "subject": {"type": "user", "id": "u"}}],
        "deletes": [{"object": object, "relation": "parent",
            "subject": {"type": "folder", "id": "f"}}],
    });
    assert_eq!((write.method.as_str(), write.json()), ("POST", expected));
    assert_eq!(write.path, format!("{REBAC}/relationships/batch"));
}

/// 401 and 403 are about this service, never about the user.
#[tokio::test]
async fn a_refused_client_is_not_a_denial() {
    for status in [401, 403] {
        let body = value!({"detail": "Insufficient scope: rebac:check required"});
        for error in errors(status, body).await {
            let expected = "Insufficient scope: rebac:check required".to_owned();
            assert_eq!(error, RelationshipError::NotPermitted(expected));
        }
    }
}

#[tokio::test]
async fn a_conflict_is_a_missing_model_or_one_that_does_not_fit() {
    let errors = errors(
        409,
        value!({"detail": "Install a relationship model first"}),
    )
    .await;
    assert_eq!(
        errors[..2],
        [RelationshipError::NoModel, RelationshipError::NoModel]
    );
    assert!(
        matches!(errors[4], RelationshipError::Rejected(_)),
        "{errors:?}"
    );
}

#[tokio::test]
async fn a_service_without_relationships_is_recognized() {
    // Pyloros and the Python service, for a path they do not have.
    for body in [
        value!({"detail": "Not Found", "status": 404}),
        value!({"detail": "Not Found"}),
    ] {
        for error in errors(404, body).await {
            assert_eq!(error, RelationshipError::Unsupported);
        }
    }
    let server = pyloros(|_| problem(404, "No relationship model installed")).await;
    let adapter = adapter(&server.url, RelationshipLimits::default());
    assert_eq!(adapter.read_model().await, Ok(None));
}

#[tokio::test]
async fn a_refused_operation_is_named_only_when_it_is_known() {
    let refusal = |operation: &str, index: Value| {
        value!({"detail": "Unknown relationship account", "operation": operation,
            "index": index})
    };
    let answers = [
        (refusal("writes", value!(1)), true),
        (refusal("writes", value!(2)), false),
        (refusal("deletes", value!(0)), false),
        (refusal("other", value!(0)), false),
        (refusal("writes", value!("1")), false),
        (
            value!({"detail": "A batch holds between 1 and 100 operations"}),
            false,
        ),
        (value!("Failed to deserialize the JSON body"), false),
    ];
    for (body, is_named) in answers {
        let answer = body.clone();
        let server = pyloros(move |_| json(422, answer.clone())).await;
        let adapter = adapter(&server.url, RelationshipLimits::default());
        let result = adapter.write(&batch(2)).await;
        match result {
            Err(RelationshipError::RefusedOperation { index, .. }) => {
                assert!(is_named && index == 1, "{body}");
            }
            Err(RelationshipError::Rejected(_)) => assert!(!is_named, "{body}"),
            other => panic!("{other:?} for {body}"),
        }
    }
    let answer = value!({"detail": "Unknown object type or permission", "index": 0});
    for error in errors(422, answer).await {
        assert!(matches!(error, RelationshipError::Rejected(_)), "{error:?}");
    }
}

/// The relay leaves such a person out. Any other refused relationship it must keep.
#[tokio::test]
async fn a_refusal_for_an_unknown_user_is_told_apart() {
    for (reason, expected) in [
        ("Unknown relationship account", true),
        ("Invalid user identifier", true),
        ("Relationship is not declared in the model", false),
        ("Invalid relationship identifier", false),
    ] {
        let answer = value!({"detail": reason, "operation": "writes", "index": 1});
        let server = pyloros(move |_| json(422, answer.clone())).await;
        let adapter = adapter(&server.url, RelationshipLimits::default());
        let result = adapter.write(&batch(2)).await;
        let Err(RelationshipError::RefusedOperation {
            is_unknown_user, ..
        }) = result
        else {
            panic!("{result:?} for {reason}");
        };
        assert_eq!(is_unknown_user, expected, "{reason}");
    }
}

#[tokio::test]
async fn overload_and_failures_are_no_answer() {
    for status in [429, 500, 502, 503, 504] {
        for error in errors(status, value!({"detail": "x"})).await {
            assert!(
                matches!(error, RelationshipError::Unavailable(_)),
                "{status}: {error:?}"
            );
        }
    }
    let unreachable = adapter(DOWN, RelationshipLimits::default());
    assert_unavailable(&ask(&unreachable, 1).await);
}

#[tokio::test]
async fn an_item_without_a_decision_has_no_answer() {
    let results = value!([
        {"allowed": true}, {"error": "unavailable"}, {"allowed": false},
        {"allowed": "yes"}, {}, null,
    ]);
    let server = pyloros(move |_| json(200, value!({"results": results}))).await;
    let adapter = adapter(&server.url, RelationshipLimits::default());
    let mut expected = vec![Decision::Allowed, Decision::NoAnswer, Decision::Denied];
    expected.extend([Decision::NoAnswer; 3]);
    assert_eq!(ask(&adapter, 6).await.unwrap(), expected);
    // Decisions that cannot be matched to the questions are worth nothing.
    for count in [1, 5, 7] {
        assert_unavailable(&ask(&adapter, count).await);
    }
}

#[tokio::test]
async fn an_unreadable_answer_is_no_answer() {
    let bodies = [
        value!({}),
        value!("<html>"),
        value!({"relationships": [{}]}),
    ];
    for body in bodies {
        for error in errors(200, body).await.into_iter().take(1) {
            assert!(
                matches!(error, RelationshipError::Unavailable(_)),
                "{error:?}"
            );
        }
    }
    let foreign = value!({"relationships": [{"object": {"type": "document", "id": "d"},
        "relation": "guest", "subject": {"type": "user", "id": "u"}}], "next_cursor": null});
    let server = pyloros(move |_| json(200, foreign.clone())).await;
    let adapter = adapter(&server.url, RelationshipLimits::default());
    assert_unavailable(&adapter.of_object(&document()).await);
}

/// Accepts requests and stays silent.
async fn silent() -> String {
    let app = axum::Router::new().fallback(|request: axum::extract::Request| async move {
        if request.uri().path() == TOKEN_PATH {
            return json(200, value!({"access_token": "t", "expires_in": 300}));
        }
        std::future::pending().await
    });
    crate::support::serve(app).await
}

#[tokio::test]
async fn a_slow_service_is_no_answer_after_the_time_limit() {
    let limits = RelationshipLimits {
        check_timeout: Duration::from_millis(100),
        call_timeout: Duration::from_millis(200),
        ..RelationshipLimits::default()
    };
    let adapter = adapter(&silent().await, limits);
    let started = Instant::now();
    assert_unavailable(&ask(&adapter, 1).await);
    assert_unavailable(&adapter.write(&batch(1)).await);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn after_failures_in_a_row_the_service_is_left_alone() {
    let limits = RelationshipLimits {
        failures_in_a_row: 3,
        pause: Duration::from_secs(60),
        ..RelationshipLimits::default()
    };
    let server = pyloros(|_| problem(503, "Relationship decision unavailable")).await;
    let adapter = adapter(&server.url, limits);
    for _ in 0..10 {
        assert_unavailable(&ask(&adapter, 1).await);
    }
    assert_eq!(calls(&server, &format!("{REBAC}/check/bulk")), 3);
}

/// A request that Pyloros refuses is an answer, so it does not hold up others.
#[tokio::test]
async fn refusals_do_not_count_as_failures() {
    let server = pyloros(|_| problem(422, "Invalid permission check")).await;
    let adapter = adapter(&server.url, RelationshipLimits::default());
    for _ in 0..10 {
        let result = ask(&adapter, 1).await;
        assert!(
            matches!(result, Err(RelationshipError::Rejected(_))),
            "{result:?}"
        );
    }
}

#[tokio::test]
async fn only_so_many_checks_run_at_once_and_they_share_one_token() {
    let running = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
    let tokens = Arc::new(AtomicUsize::new(0));
    let (seen, asked) = (running.clone(), tokens.clone());
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let (seen, asked) = (seen.clone(), asked.clone());
        async move {
            if request.uri().path() == TOKEN_PATH {
                asked.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                return json(200, value!({"access_token": "t", "expires_in": 300}));
            }
            let now = seen.0.fetch_add(1, Ordering::SeqCst) + 1;
            seen.1.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            seen.0.fetch_sub(1, Ordering::SeqCst);
            json(200, value!({"results": [{"allowed": true}]}))
        }
    });
    let limits = RelationshipLimits {
        concurrent_checks: 2,
        check_timeout: Duration::from_secs(10),
        ..RelationshipLimits::default()
    };
    let adapter = Arc::new(adapter(&crate::support::serve(app).await, limits));
    let mut all = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let adapter = adapter.clone();
        all.spawn(async move { ask(&adapter, 1).await.unwrap() });
    }
    while let Some(decisions) = all.join_next().await {
        assert_eq!(decisions.unwrap(), [Decision::Allowed]);
    }
    assert_eq!(running.1.load(Ordering::SeqCst), 2);
    assert_eq!(tokens.load(Ordering::SeqCst), 1);
}

/// A Pyloros that allows everything and gives out the tokens `token-1`, `token-2` and so on,
/// which end after `lifetime` seconds. It takes the time in the lock for each.
async fn slow_tokens(lifetime: u64) -> (String, Arc<AtomicUsize>, Arc<Mutex<Duration>>) {
    let tokens = Arc::new(AtomicUsize::new(0));
    let delay = Arc::new(Mutex::new(Duration::ZERO));
    let state = (tokens.clone(), delay.clone());
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let (tokens, delay) = state.clone();
        async move {
            if request.uri().path() != TOKEN_PATH {
                return json(200, value!({"results": [{"allowed": true}]}));
            }
            let token = format!("token-{}", tokens.fetch_add(1, Ordering::SeqCst) + 1);
            let delay = *delay.lock().unwrap();
            tokio::time::sleep(delay).await;
            json(200, value!({"access_token": token, "expires_in": lifetime}))
        }
    });
    (crate::support::serve(app).await, tokens, delay)
}

/// Regression: each check dropped the request for a token when its time was up, and the
/// next one started again. So nothing was decided as long as tokens took that long.
#[tokio::test]
async fn a_token_that_takes_longer_than_a_check_arrives_all_the_same() {
    let (url, tokens, delay) = slow_tokens(300).await;
    *delay.lock().unwrap() = Duration::from_millis(500);
    let limits = RelationshipLimits {
        check_timeout: Duration::from_millis(200),
        failures_in_a_row: 100,
        ..RelationshipLimits::default()
    };
    let adapter = adapter(&url, limits);
    assert_unavailable(&ask(&adapter, 1).await);
    let started = Instant::now();
    while ask(&adapter, 1).await.is_err() {
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(tokens.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_token_is_replaced_while_it_still_works() {
    // So short that it is due at once.
    let (url, tokens, delay) = slow_tokens(20).await;
    let limits = RelationshipLimits {
        check_timeout: Duration::from_secs(5),
        ..RelationshipLimits::default()
    };
    let adapter = adapter(&url, limits.clone());
    ask(&adapter, 1).await.unwrap();
    // The next attempt has to wait a little, however many calls there are.
    for _ in 0..5 {
        ask(&adapter, 1).await.unwrap();
    }
    assert_eq!(tokens.load(Ordering::SeqCst), 1);

    *delay.lock().unwrap() = Duration::from_secs(60);
    tokio::time::sleep(limits.pause).await;
    let started = Instant::now();
    for _ in 0..5 {
        ask(&adapter, 1).await.unwrap();
    }
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(tokens.load(Ordering::SeqCst), 2);
}

/// Accepts only tokens after the first.
async fn after_a_change_of_permissions() -> Server {
    pyloros(|request| match request.header("authorization") {
        "Bearer token-1" => problem(403, "Insufficient scope: rebac:check required"),
        _ => json(200, value!({"results": [{"allowed": true}]})),
    })
    .await
}

#[tokio::test]
async fn a_refused_token_is_replaced_once() {
    let limits = RelationshipLimits {
        min_token_age: Duration::ZERO,
        ..RelationshipLimits::default()
    };
    let server = after_a_change_of_permissions().await;
    let renewing = adapter(&server.url, limits.clone());
    assert_eq!(ask(&renewing, 1).await.unwrap(), [Decision::Allowed]);
    assert_eq!(calls(&server, TOKEN_PATH), 2);

    let server = pyloros(|_| problem(401, "Relationship token required")).await;
    let refused = adapter(&server.url, limits);
    let result = ask(&refused, 1).await;
    assert!(
        matches!(result, Err(RelationshipError::NotPermitted(_))),
        "{result:?}"
    );
    assert_eq!(calls(&server, TOKEN_PATH), 2);
}

/// Pyloros limits how many tokens a client gets, which all of the service needs.
#[tokio::test]
async fn a_new_token_is_not_replaced_when_it_is_refused() {
    let server = after_a_change_of_permissions().await;
    let adapter = adapter(&server.url, RelationshipLimits::default());
    for _ in 0..3 {
        let result = ask(&adapter, 1).await;
        assert!(
            matches!(result, Err(RelationshipError::NotPermitted(_))),
            "{result:?}"
        );
    }
    assert_eq!(calls(&server, TOKEN_PATH), 1);
}

#[tokio::test]
async fn without_a_token_nothing_is_asked() {
    for (status, is_refusal) in [(400, true), (401, true), (429, false), (500, false)] {
        let server = Server::json(status, value!({"error": "x"})).await;
        let adapter = adapter(&server.url, RelationshipLimits::default());
        let result = ask(&adapter, 1).await;
        match is_refusal {
            true => assert!(matches!(result, Err(RelationshipError::NotPermitted(_)))),
            false => assert_unavailable(&result),
        }
        assert_eq!(calls(&server, TOKEN_PATH), server.requests().len());
    }
}

#[tokio::test]
async fn missing_permissions_of_the_client_are_found() {
    for (scope, missing) in [
        (
            value!("directory:read rebac:check"),
            vec!["rebac:manage", "rebac:read"],
        ),
        (value!(SCOPES), vec![]),
        (
            value!(null),
            vec!["rebac:manage", "rebac:check", "rebac:read"],
        ),
    ] {
        let token = value!({"access_token": "t", "expires_in": 300, "scope": scope});
        let server = Server::json(200, token).await;
        let adapter = adapter(&server.url, RelationshipLimits::default());
        assert_eq!(adapter.missing_scopes().await, Ok(missing));
        let asked = server.request();
        assert!(!asked.form().contains_key("scope"));
    }
}
