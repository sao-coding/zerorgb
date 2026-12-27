//! Shared `ApiError` constructors for `zerorgb-service`.

use zerorgb_api::{ApiError, ErrorCode};

pub type Result<T> = std::result::Result<T, ApiError>;

pub(crate) fn internal_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::Internal, key, msg)
}

pub(crate) fn invalid_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::InvalidArgument, key, msg)
}

pub(crate) fn not_found_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::NotFound, key, msg)
}
