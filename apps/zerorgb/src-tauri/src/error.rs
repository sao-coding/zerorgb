//! Shared error helpers. Commands return `zerorgb_api::ApiError` (wire format `{code,message}`).

pub use zerorgb_api::ApiError;
use zerorgb_api::ErrorCode;

pub type Result<T> = std::result::Result<T, ApiError>;

pub fn internal_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::Internal, key, msg)
}
pub fn invalid_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::InvalidArgument, key, msg)
}
pub fn not_found_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::NotFound, key, msg)
}
pub fn permission_denied_key(key: impl Into<String>, msg: impl Into<String>) -> ApiError {
    ApiError::with_key(ErrorCode::PermissionDenied, key, msg)
}
