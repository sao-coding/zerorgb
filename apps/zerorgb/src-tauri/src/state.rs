use std::sync::Arc;
use zerorgb_runtime::Runtime;
use zerorgb_service::ProfileService;

/// Managed state: the runtime (if it started) and the shared service.
pub struct AppState {
    pub runtime: Option<Arc<Runtime>>,
    pub service: Arc<ProfileService>,
}
