use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

/// An HTTP error with a JSON body `{"error": "...", "code": "..."}`.
pub struct AppError {
    pub status: StatusCode,
    pub error: anyhow::Error,
    /// Machine-readable reason; derived from the status when not set.
    pub code: Option<&'static str>,
}

pub type ApiResult<T> = Result<T, AppError>;

/// The runtime image a VM or build asked for is not installed on this host.
pub const IMAGE_MISSING: &str = "image_missing";
/// The build artifact a VM asked for does not exist (never built, or already used).
pub const ARTIFACT_MISSING: &str = "artifact_missing";

impl AppError {
    pub fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        Self { status, error: anyhow::anyhow!(msg.into()), code: None }
    }

    pub fn with_code(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self { status, error: anyhow::anyhow!(msg.into()), code: Some(code) }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let code = self.code.unwrap_or(match self.status {
            StatusCode::BAD_REQUEST => "invalid_request",
            StatusCode::NOT_FOUND => "not_found",
            StatusCode::CONFLICT => "conflict",
            StatusCode::SERVICE_UNAVAILABLE => "no_capacity",
            _ => "internal",
        });
        let error = format!("{:#}", self.error);
        tracing::warn!(status = %self.status, code, %error, "request failed");
        (self.status, Json(serde_json::json!({ "error": error, "code": code }))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        Self { status: StatusCode::INTERNAL_SERVER_ERROR, error: e.into(), code: None }
    }
}
