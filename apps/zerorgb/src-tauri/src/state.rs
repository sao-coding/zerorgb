use std::sync::Arc;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_mqtt::MqttManagerHandle;
use zerorgb_runtime::Runtime;
use zerorgb_service::ProfileService;

/// Managed state: the runtime (if it started), the startup error, and the shared service.
pub struct AppState {
    pub runtime: Option<Arc<Runtime>>,
    pub startup_error: Option<String>,
    pub service: Arc<ProfileService>,
    pub mqtt: Option<MqttManagerHandle>,
    pub http: Option<zerorgb_http::HttpServerHandle>,
    pub openrgb: Option<zerorgb_openrgb::OpenRgbServerHandle>,
}

impl AppState {
    pub fn runtime(&self) -> Result<&Arc<Runtime>, ApiError> {
        self.runtime.as_ref().ok_or_else(|| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.runtime.unavailable",
                self.startup_error
                    .clone()
                    .unwrap_or_else(|| "runtime not running".into()),
            )
        })
    }
}
