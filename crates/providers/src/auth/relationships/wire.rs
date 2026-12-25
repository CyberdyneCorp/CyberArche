//! Requests and answers as `openapi/rebac.yaml` of Pyloros describes them.

use crate::json::{filled_text, list};
use cyberarche_application::ports::relationships::{
    Check, Decision, Operation, RelationshipBatch, RelationshipError,
};
use cyberarche_domain::ids::UserId;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use reqwest::StatusCode;
use serde_json::{Value, json};

/// How Pyloros refuses a user without an account, and an id that no account can have.
const UNKNOWN_USER: [&str; 2] = ["Unknown relationship account", "Invalid user identifier"];

fn object(object: &ObjectRef) -> Value {
    json!({"type": object.kind.as_str(), "id": object.id})
}

fn relationship(relationship: &Relationship) -> Value {
    let (kind, id) = relationship.subject();
    json!({
        "object": object(&relationship.object),
        "relation": relationship.relation(),
        "subject": {"type": kind, "id": id},
    })
}

pub(super) fn batch(batch: &RelationshipBatch) -> Value {
    let all = |list: &[Relationship]| list.iter().map(relationship).collect::<Vec<_>>();
    json!({"writes": all(&batch.writes), "deletes": all(&batch.deletes)})
}

pub(super) fn bulk_check(user: &UserId, checks: &[Check]) -> Value {
    let checks = checks.iter().map(
        |check| json!({"object": object(&check.object), "permission": check.permission.as_str()}),
    );
    json!({"user_id": user.as_str(), "checks": checks.collect::<Vec<_>>()})
}

/// One decision for each of `count` checks, or `None` for an unusable answer.
pub(super) fn read_decisions(answer: &Value, count: usize) -> Option<Vec<Decision>> {
    let results = list(answer, "results");
    let decisions = results.iter().map(|result| match result.get("allowed") {
        Some(Value::Bool(true)) => Decision::Allowed,
        Some(Value::Bool(false)) => Decision::Denied,
        _ => Decision::NoAnswer,
    });
    (results.len() == count).then(|| decisions.collect())
}

fn read_relationship(assignment: &Value) -> Option<Relationship> {
    let typed = |field: &str| {
        let value = assignment.get(field)?;
        Some((value.get("type")?.as_str()?, value.get("id")?.as_str()?))
    };
    let (kind, id) = typed("object")?;
    let object = ObjectRef::new(ObjectType::parse(kind)?, id);
    let relation = assignment.get("relation")?.as_str()?;
    Relationship::parse(object, relation, typed("subject")?)
}

/// The relationships of a page, and the cursor of the next one if there is one.
pub(super) fn read_page(answer: &Value) -> Option<(Vec<Relationship>, Option<String>)> {
    let page = answer.get("relationships")?.as_array()?;
    let page: Option<Vec<_>> = page.iter().map(read_relationship).collect();
    Some((page?, filled_text(answer, "next_cursor")))
}

fn reason(status: StatusCode, problem: &Value) -> String {
    filled_text(problem, "detail").unwrap_or_else(|| format!("status {status}"))
}

/// A path that the service does not have also answers with 404.
pub(super) fn is_missing_route(problem: &Value) -> bool {
    filled_text(problem, "detail").is_none_or(|detail| detail == "Not Found")
}

/// What an answer means that is not the expected one.
pub(super) fn read_error(status: StatusCode, problem: &Value) -> RelationshipError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            RelationshipError::NotPermitted(reason(status, problem))
        }
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => RelationshipError::Unsupported,
        StatusCode::CONFLICT => RelationshipError::NoModel,
        StatusCode::TOO_MANY_REQUESTS => RelationshipError::Unavailable(reason(status, problem)),
        _ if status.is_server_error() => RelationshipError::Unavailable(reason(status, problem)),
        _ => RelationshipError::Rejected(reason(status, problem)),
    }
}

/// The operation that a refused batch names, if it is one of the batch.
pub(super) fn read_refused(
    status: StatusCode,
    problem: &Value,
    batch: &RelationshipBatch,
) -> Option<RelationshipError> {
    if status != StatusCode::UNPROCESSABLE_ENTITY {
        return None;
    }
    let (operation, count) = match problem.get("operation")?.as_str()? {
        "writes" => (Operation::Write, batch.writes.len()),
        "deletes" => (Operation::Delete, batch.deletes.len()),
        _ => return None,
    };
    let index = problem.get("index")?.as_u64()?.try_into().ok()?;
    let reason = reason(status, problem);
    (index < count).then(|| RelationshipError::RefusedOperation {
        operation,
        index,
        is_unknown_user: UNKNOWN_USER.contains(&reason.as_str()),
        reason,
    })
}
