use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_mqtt::MqttManagerHandle;
use zerorgb_runtime::Runtime;

use crate::profiles::store::ProfileStore;
use crate::system::auto_profile::AutoProfileManager;

/// Managed state: the runtime (if it started) or the startup error to show in the UI.
pub struct AppState {
    pub runtime: Option<Arc<Runtime>>,
    pub startup_error: Option<String>,
    pub profiles: ProfileStore,
    pub auto_profile: Arc<AutoProfileManager>,
    pub mqtt: Option<MqttManagerHandle>,
    pub http: Option<zerorgb_http::HttpServerHandle>,
    pub openrgb: Option<zerorgb_openrgb::OpenRgbServerHandle>,
    pub apply_depth: AtomicUsize,
}

pub struct ApplyGuard<'a>(&'a AtomicUsize);

impl Drop for ApplyGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl AppState {
    pub fn begin_apply(&self) -> ApplyGuard<'_> {
        self.apply_depth.fetch_add(1, Ordering::Acquire);
        ApplyGuard(&self.apply_depth)
    }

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
