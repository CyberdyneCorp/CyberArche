use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use cyberarche_application::AppError;
use cyberarche_domain::DomainError;
use serde_json::{Value, json};

/// Why a request failed, as the client sees it.
#[derive(Debug)]
pub enum ApiError {
    App(AppError),
    /// The request does not have the expected form.
    Invalid(Problem),
    Status(StatusCode, &'static str),
}

#[derive(Debug)]
pub struct Problem {
    pub kind: &'static str,
    /// Where the problem is, such as `["body", "name"]`.
    pub location: Vec<Value>,
    pub message: String,
}

impl<E: Into<AppError>> From<E> for ApiError {
    fn from(error: E) -> Self {
        Self::App(error.into())
    }
}

impl From<Problem> for ApiError {
    fn from(problem: Problem) -> Self {
        Self::Invalid(problem)
    }
}

/// The status and the name clients know the error by.
fn describe(error: &DomainError) -> (StatusCode, &'static str) {
    match error {
        DomainError::NotAuthenticated(_) => (StatusCode::UNAUTHORIZED, "NotAuthenticated"),
        DomainError::NotAuthorized(_) => (StatusCode::FORBIDDEN, "NotAuthorized"),
        DomainError::NotFound(_) => (StatusCode::NOT_FOUND, "NotFound"),
        DomainError::Conflict(_) => (StatusCode::CONFLICT, "Conflict"),
        DomainError::ValidationFailed(_) => (StatusCode::UNPROCESSABLE_ENTITY, "ValidationFailed"),
        DomainError::UpstreamUnavailable(_) => {
            (StatusCode::SERVICE_UNAVAILABLE, "UpstreamUnavailable")
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::App(AppError::Domain(error)) => {
                let (status, name) = describe(&error);
                let body = json!({"error": name, "detail": error.to_string()});
                (status, Json(body)).into_response()
            }
            Self::App(AppError::Internal(error)) => {
                tracing::error!(error = format!("{error:#}"), "request failed");
                let status = StatusCode::INTERNAL_SERVER_ERROR;
                (status, "Internal Server Error").into_response()
            }
            Self::Invalid(problem) => {
                let detail = json!({
                    "type": problem.kind,
                    "loc": problem.location,
                    "msg": problem.message,
                });
                let body = Json(json!({"detail": [detail]}));
                (StatusCode::UNPROCESSABLE_ENTITY, body).into_response()
            }
            Self::Status(status, detail) => {
                (status, Json(json!({"detail": detail}))).into_response()
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn an_unavailable_service_maps_to_503() {
        let (status, name) = describe(&DomainError::UpstreamUnavailable("down".to_owned()));
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(name, "UpstreamUnavailable");
    }

    #[tokio::test]
    async fn internal_errors_do_not_reach_the_client() {
        let error = ApiError::from(anyhow::anyhow!("password=hunter2"));
        let response = error.into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), 1024).await;
        assert_eq!(body.unwrap(), "Internal Server Error");
    }
}
