//! A server that speaks `openapi/rebac.yaml` of Pyloros over the in-memory graph. It
//! accepts only the exact shapes from there.

use super::support::{json, serve};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use cyberarche_application::memory::MemoryRelationships;
use cyberarche_application::ports::relationships::{
    Check, Decision, Operation, RelationshipBatch, RelationshipError, Relationships,
};
use cyberarche_application::use_cases::access_rows::canonical_user;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission, Relationship};
use reqwest::Url;
use serde_json::{Value, json as value};
use std::collections::HashMap;
use std::sync::Arc;

const TOKEN: &str = "Bearer graph-token";

pub async fn start(accounts: &[UserId]) -> String {
    let fake = Fake {
        graph: MemoryRelationships::with_accounts(accounts.iter().cloned()),
        accounts: accounts.to_vec(),
    };
    serve(Router::new().fallback(answer).with_state(Arc::new(fake))).await
}

struct Fake {
    graph: MemoryRelationships,
    /// Their ids are taken for UUIDs, whatever they are.
    accounts: Vec<UserId>,
}

async fn answer(State(fake): State<Arc<Fake>>, request: Request) -> Response {
    let graph = &fake.graph;
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().to_owned();
    if path == "/api/v1/auth/oauth2/token" {
        let scope = "directory:read rebac:check rebac:manage rebac:read";
        let token = value!({"access_token": "graph-token", "token_type": "Bearer",
            "expires_in": 300, "scope": scope});
        return json(200, token);
    }
    if parts.headers["authorization"] != TOKEN {
        return problem(401, "Service token required", value!({}));
    }
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let path = path.strip_prefix("/api/v1/clients/me/rebac/");
    match (parts.method.as_str(), path.unwrap_or_default()) {
        ("GET", "model") => read_model(graph).await,
        ("PUT", "model") => {
            let model = serde_json::from_value(body).unwrap();
            let conflict = "Stored relationships conflict with the proposed model";
            match graph.write_model(&model).await {
                Err(RelationshipError::Rejected(reason)) if reason == conflict => {
                    problem(409, conflict, value!({}))
                }
                written => done(written),
            }
        }
        ("GET", "relationships") => list(graph, parts.uri.query().unwrap()).await,
        ("POST", "relationships/batch") => write(graph, &body).await,
        ("POST", "check/bulk") => check(&fake, &body).await,
        _ => problem(404, "Not Found", value!({})),
    }
}

fn problem(status: u16, title: &str, more: Value) -> Response {
    let mut body = value!({"type": "about:blank", "title": title, "status": status,
        "detail": title});
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    json(status, body)
}

fn failed(error: RelationshipError) -> Response {
    match error {
        RelationshipError::NoModel => {
            problem(409, "Install a relationship model first", value!({}))
        }
        RelationshipError::RefusedOperation {
            operation,
            index,
            reason,
            ..
        } => {
            let operation = match operation {
                Operation::Write => "writes",
                Operation::Delete => "deletes",
            };
            problem(
                422,
                &reason,
                value!({"operation": operation, "index": index}),
            )
        }
        RelationshipError::Rejected(reason) => problem(422, &reason, value!({})),
        other => panic!("{other}"),
    }
}

fn done(result: Result<(), RelationshipError>) -> Response {
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failed(error),
    }
}

async fn read_model(graph: &MemoryRelationships) -> Response {
    match graph.read_model().await.unwrap() {
        Some(model) => json(200, value!(model)),
        None => problem(404, "No relationship model installed", value!({})),
    }
}

fn object(value: &Value) -> ObjectRef {
    let [kind, id] = ["type", "id"].map(|field| value[field].as_str().unwrap());
    let object = ObjectRef::new(ObjectType::parse(kind).unwrap(), id);
    assert_eq!(*value, value!({"type": kind, "id": id}));
    object
}

fn assignment(relationship: &Relationship) -> Value {
    let object = &relationship.object;
    let (kind, id) = relationship.subject();
    value!({"object": {"type": object.kind.as_str(), "id": object.id},
        "relation": relationship.relation(), "subject": {"type": kind, "id": id}})
}

fn relationship(value: &Value) -> Relationship {
    let subject = ["type", "id"].map(|field| value["subject"][field].as_str().unwrap());
    let relation = value["relation"].as_str().unwrap();
    let object = object(&value["object"]);
    let read = Relationship::parse(object, relation, (subject[0], subject[1])).unwrap();
    assert_eq!(*value, assignment(&read));
    read
}

fn array(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

async fn write(graph: &MemoryRelationships, body: &Value) -> Response {
    assert_eq!(body.as_object().unwrap().len(), 2);
    let all = |field: &str| array(&body[field]).iter().map(relationship).collect();
    let batch = RelationshipBatch {
        writes: all("writes"),
        deletes: all("deletes"),
    };
    done(graph.write(&batch).await)
}

async fn check(fake: &Fake, body: &Value) -> Response {
    assert_eq!(body.as_object().unwrap().len(), 2);
    let checks: Vec<Check> = array(&body["checks"])
        .iter()
        .map(|item| {
            let name = item["permission"].as_str().unwrap();
            assert_eq!(item.as_object().unwrap().len(), 2);
            let object = object(&item["object"]);
            let known = Permission::ALL.into_iter().flat_map(|permission| {
                let on = Check::on(object.clone(), permission);
                let inside = Check {
                    is_inside: true,
                    ..on.clone()
                };
                [on, inside]
            });
            let mut known = known.filter(|check| check.permission_name() == name);
            known.next().unwrap()
        })
        .collect();
    let user = body["user_id"].as_str().unwrap().into();
    if !fake.accounts.contains(&user) && canonical_user(&user).is_none() {
        return problem(422, "user_id: UUID parsing failed", value!({}));
    }
    let decisions = match fake.graph.check_bulk(&user, &checks).await {
        Ok(decisions) => decisions,
        Err(error) => return failed(error),
    };
    let results = decisions.iter().map(|decision| match decision {
        Decision::Allowed => value!({"allowed": true}),
        Decision::Denied => value!({"allowed": false}),
        Decision::NoAnswer => value!({"error": "unavailable"}),
    });
    json(200, value!({"results": results.collect::<Vec<_>>()}))
}

/// Pages of two at most, so that every reader has to follow the cursor.
async fn list(graph: &MemoryRelationships, query: &str) -> Response {
    let url = Url::parse(&format!("http://x/?{query}")).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert!((1..=1_000).contains(&query["limit"].parse::<usize>().unwrap()));
    let kind = ObjectType::parse(&query["object_type"]).unwrap();
    let object = ObjectRef::new(kind, &*query["object_id"]);
    let all = graph.of_object(&object).await.unwrap();
    let start = query
        .get("cursor")
        .map_or(0, |cursor| cursor.parse().unwrap());
    let end = start + 2;
    let page: Vec<Value> = all.iter().skip(start).take(2).map(assignment).collect();
    let next = (end < all.len()).then(|| end.to_string());
    json(200, value!({"relationships": page, "next_cursor": next}))
}
