//! Log directory lookup for the settings page, so users can find and send their logs.

use crate::error::{internal, Result};

fn dir() -> Result<std::path::PathBuf> {
    crate::system::log_dir().ok_or_else(|| internal("cannot resolve the log directory"))
}

/// Absolute path of the log directory (`%APPDATA%\zerorgb\logs`).
#[tauri::command]
pub fn log_dir() -> Result<String> {
    Ok(dir()?.display().to_string())
}

/// Open the log directory in the system file manager (created first if missing).
#[tauri::command]
pub fn open_log_dir() -> Result<()> {
    let dir = dir()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| internal(format!("cannot create {}: {e}", dir.display())))?;
    // explorer.exe returns exit code 1 even on success, so only spawn failures are errors.
    std::process::Command::new("explorer")
        .arg(&dir)
        .spawn()
        .map_err(|e| internal(format!("cannot open {}: {e}", dir.display())))?;
    Ok(())
}
