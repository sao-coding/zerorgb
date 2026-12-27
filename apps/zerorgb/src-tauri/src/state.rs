use std::sync::Arc;

use crate::daemon::DaemonManager;

/// Managed state for the thin Tauri window over `zerorgb daemon`.
pub struct AppState {
    pub daemon: Arc<DaemonManager>,
}
