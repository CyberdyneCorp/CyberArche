use crate::json::{filled_text, text};
use cyberarche_application::ports::identity::Claims;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::pyvalue::py_str;
use serde_json::Value;

/// Reads the claims of a verified token. A user without an organization gets a
/// tenant of their own.
pub(super) fn read_claims(payload: &Value, tenant_claim: &str) -> AppResult<Claims> {
    let subject = filled_text(payload, "sub")
        .ok_or_else(|| AppError::not_authenticated("token has no subject"))?;
    let scopes = text(payload, "scope");
    let token_use = payload.get("token_use").and_then(Value::as_str);
    Ok(Claims {
        tenant_id: read_tenant(payload, tenant_claim).unwrap_or_else(|| subject.clone()),
        email: filled_text(payload, "email"),
        scopes: scopes.split_whitespace().map(str::to_owned).collect(),
        is_service: token_use == Some("client") || payload.get("client_id").is_some(),
        subject,
    })
}

/// CyberdyneAuth sends the organization as an object, `org: {id, short_name}`,
/// so this looks for the claim itself, then for the path, then for that object.
fn read_tenant(payload: &Value, claim: &str) -> Option<String> {
    let at_path = || {
        let mut parts = claim.split('.');
        parts.try_fold(payload, |value, part| value.get(part))
    };
    let present = |value: &&Value| !value.is_null();
    let tenant = payload.get(claim).filter(present);
    let tenant = tenant.or_else(at_path).filter(present);
    let tenant = tenant.or_else(|| payload.get("org"))?;
    let tenant = if tenant.is_object() {
        tenant.get("id")?
    } else {
        tenant
    };
    let tenant = Some(tenant).filter(present).map(py_str);
    tenant.filter(|tenant| !tenant.is_empty())
}
