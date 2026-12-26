//! App preferences kept in `config.json` (saved and recent picker colours) and desktop helpers.

use tauri::State;

use crate::error::internal_key;
use crate::state::AppState;
use crate::system::auto_profile::Helper;
use zerorgb_api::{ApiError, ErrorCode};
pub use zerorgb_service::{
    AppSettings, AutoProfileConfig, Onboarding, OnboardingView, PlatformCapabilities,
};

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> AppSettings {
    state.service.get_app_settings()
}

/// Store the picker colours in `config.json` and return what was kept after validation.
#[tauri::command]
pub fn update_app_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, ApiError> {
    state.service.update_app_settings(settings)
}

/// Absolute path of the config directory (`%APPDATA%\zerorgb`, holds `config.json`).
#[tauri::command]
pub fn config_dir_path(state: State<'_, AppState>) -> String {
    state.service.paths().config_dir.display().to_string()
}

/// Open the config directory in the system file manager (created first if missing).
#[tauri::command]
pub fn open_config_dir(state: State<'_, AppState>) -> Result<(), ApiError> {
    let dir = state.service.paths().config_dir.clone();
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

/// Managed state: this process was started with `--minimized`.
pub struct LaunchedMinimized(pub bool);

#[tauri::command]
pub fn get_onboarding(
    state: State<'_, AppState>,
    minimized: State<'_, LaunchedMinimized>,
) -> OnboardingView {
    state.service.get_onboarding(minimized.0)
}

#[tauri::command]
pub fn set_onboarding(state: State<'_, AppState>, onboarding: Onboarding) -> Result<(), ApiError> {
    state.service.set_onboarding(onboarding)
}

#[tauri::command]
pub fn get_auto_profile_config(state: State<'_, AppState>) -> AutoProfileConfig {
    state.service.get_auto_profile_config()
}

#[tauri::command]
pub fn set_auto_profile_config(
    state: State<'_, AppState>,
    config: AutoProfileConfig,
) -> Result<AutoProfileConfig, ApiError> {
    state.service.set_auto_profile_config(config)
}

#[tauri::command]
pub fn list_running_processes(state: State<'_, AppState>) -> Vec<String> {
    state.service.list_running_processes()
}

/// What this operating system offers; the UI leaves out the rest.
#[tauri::command]
pub fn get_platform_capabilities(state: State<'_, AppState>) -> PlatformCapabilities {
    state.service.platform_capabilities()
}

/// Whether auto-profile rules need an extension of the desktop, which only the user may install.
#[tauri::command]
pub async fn get_foreground_helper() -> Helper {
    crate::system::auto_profile::foreground_helper().await
}

#[tauri::command]
pub async fn install_foreground_helper() -> Result<Helper, ApiError> {
    crate::system::auto_profile::install_foreground_helper()
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("GNOME extension: {e}")))
}
