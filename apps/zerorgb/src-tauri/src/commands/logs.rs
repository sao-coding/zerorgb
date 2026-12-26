//! Log directory lookup for the settings page, so users can find and send their logs.

use tauri::State;

use crate::error::{internal_key, Result};
use crate::state::AppState;

/// Absolute path of the log directory (`%APPDATA%\zerorgb\logs`).
#[tauri::command]
pub fn log_dir(state: State<'_, AppState>) -> String {
    state.service.paths().log_dir.display().to_string()
}

/// Open the log directory in the system file manager (created first if missing).
#[tauri::command]
pub fn open_log_dir(state: State<'_, AppState>) -> Result<()> {
    let dir = state.service.paths().log_dir.clone();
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
