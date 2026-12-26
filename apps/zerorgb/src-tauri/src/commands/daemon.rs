//! Generic daemon RPC proxy and daemon lifecycle commands.

use tauri::{AppHandle, State};
use zerorgb_api::ApiError;

use crate::state::AppState;

/// Forward any daemon RPC method and snake_case JSON parameters to `zerorgb daemon`.
#[tauri::command]
pub async fn daemon_call(
    state: State<'_, AppState>,
    method: String,
    params: serde_json::Value,
) -> Result<serde_json::Value, ApiError> {
    state.daemon.call(&method, params).await
}

/// Ask the background daemon to shut down cleanly (used on desktops without a system tray, such as
/// stock GNOME) and close the desktop window once it exits.
#[tauri::command]
pub async fn quit_daemon(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    state.daemon.shutdown_and_wait().await?;
    app.exit(0);
    Ok(())
}
