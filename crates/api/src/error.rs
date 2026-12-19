use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use proto::{error_code, ErrorBody};

/// An API error: HTTP status + `{"error", "code", "hint"}` body (`proto::ErrorBody`).
pub struct AppError {
    pub status: StatusCode,
    pub error: anyhow::Error,
    pub code: &'static str,
    pub hint: Option<String>,
}

pub type ApiResult<T> = Result<T, AppError>;

impl AppError {
    /// The code is derived from the status; override it with [`AppError::code`].
    pub fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        let code = match status {
            StatusCode::BAD_REQUEST => error_code::INVALID_REQUEST,
            StatusCode::NOT_FOUND => error_code::NOT_FOUND,
            StatusCode::CONFLICT => error_code::CONFLICT,
            StatusCode::UNAUTHORIZED => error_code::UNAUTHORIZED,
            _ => error_code::INTERNAL,
        };
        Self { status, error: anyhow::anyhow!(msg.into()), code, hint: None }
    }

    pub fn code(mut self, code: &'static str) -> Self {
        self.code = code;
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let error = format!("{:#}", self.error);
        tracing::warn!(status = %self.status, code = self.code, %error, "request failed");
        let body = ErrorBody { error, code: self.code.to_string(), hint: self.hint };
        (self.status, Json(body)).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        let error = e.into();
        // The host agent said the request itself can't be done: pass that on.
        if let Some(r) = error.chain().find_map(|c| c.downcast_ref::<Refused>()) {
            return Self::new(r.status, r.message.clone());
        }
        let code = Coded::find(&error).map_or(error_code::INTERNAL, |c| c.code);
        Self { status: StatusCode::INTERNAL_SERVER_ERROR, error, code, hint: None }
    }
}

/// The host agent answered 400, 404 or 409 to something a user asked for directly (a backup, a
/// restore, a resize): the API answers the same, not 500.
#[derive(Debug)]
pub struct Refused {
    pub status: StatusCode,
    pub message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refused {}

/// An error with a machine-readable code (`proto::error_code`), carried through `anyhow`.
/// A failed deployment records the code of the first `Coded` in its error chain.
#[derive(Debug)]
pub struct Coded {
    pub code: &'static str,
    pub message: String,
}

impl Coded {
    pub fn err(code: &'static str, message: impl Into<String>) -> anyhow::Error {
        anyhow::Error::new(Self { code, message: message.into() })
    }

    pub fn find(e: &anyhow::Error) -> Option<&Coded> {
        e.chain().find_map(|c| c.downcast_ref::<Coded>())
    }
}

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Coded {}
