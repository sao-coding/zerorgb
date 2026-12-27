//! Log directory opener using daemon-reported `log_dir`.

use tauri::State;

use crate::error::{internal_key, Result};
use crate::state::AppState;

/// Open the daemon's log directory in the system file manager (created first if missing).
#[tauri::command]
pub async fn open_log_dir(state: State<'_, AppState>) -> Result<()> {
    let dir = state.daemon.paths().await?.log_dir;
    std::fs::create_dir_all(&dir).map_err(|e| {
        internal_key(
            "errors.settings.createDirFailed",
            format!("cannot create {}: {e}", dir.display()),
        )
        .with_param("path", dir.display().to_string())
        .with_param("detail", e.to_string())
    })?;
    crate::platform::open_folder(&dir).map_err(|e| {
        internal_key(
            "errors.settings.openDirFailed",
            format!("cannot open {}: {e}", dir.display()),
        )
        .with_param("path", dir.display().to_string())
        .with_param("detail", e.to_string())
    })?;
    Ok(())
}
