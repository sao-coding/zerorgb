use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use zerorgb_api::{ApiError, ErrorCode};

/// Error answered as `{ "error": { "code", "message", ... } }`.
#[derive(Debug)]
pub struct HttpError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub key: Option<String>,
    pub params: Option<BTreeMap<String, String>>,
}

impl HttpError {
    pub fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.to_owned(),
            message: message.into(),
            key: None,
            params: None,
        }
    }
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_argument", message)
    }
}

pub fn code_str(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::NotFound => "not_found",
        ErrorCode::InvalidArgument => "invalid_argument",
        ErrorCode::Unsupported => "unsupported",
        ErrorCode::PermissionDenied => "permission_denied",
        ErrorCode::Internal => "internal",
    }
}

pub fn status_of(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::InvalidArgument => StatusCode::BAD_REQUEST,
        ErrorCode::Unsupported => StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::PermissionDenied => StatusCode::FORBIDDEN,
        ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a BTreeMap<String, String>>,
}

pub(crate) fn error_body_value(
    code: &str,
    message: &str,
    key: Option<&str>,
    params: Option<&BTreeMap<String, String>>,
) -> Value {
    serde_json::to_value(ErrorBody {
        code,
        message,
        key,
        params,
    })
    .expect("error body serializes to JSON")
}

pub(crate) fn api_error_value(e: &ApiError) -> Value {
    error_body_value(
        code_str(e.code),
        &e.message,
        e.key.as_deref(),
        e.params.as_ref(),
    )
}

impl From<ApiError> for HttpError {
    fn from(e: ApiError) -> Self {
        Self {
            status: status_of(e.code),
            code: code_str(e.code).into(),
            message: e.message,
            key: e.key,
            params: e.params,
        }
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let body = error_body_value(
            &self.code,
            &self.message,
            self.key.as_deref(),
            self.params.as_ref(),
        );
        (self.status, Json(json!({ "error": body }))).into_response()
    }
}
