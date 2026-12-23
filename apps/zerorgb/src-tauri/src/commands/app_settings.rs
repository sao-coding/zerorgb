//! App preferences kept in `config.json` (saved and recent picker colours) and the config folder.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::error::{internal_key, Result};
use crate::platform::Capabilities;
use crate::profiles::types::{AutoProfileRule, Onboarding};
use crate::state::AppState;
use crate::system::auto_profile::Helper;
use zerorgb_api::{ApiError, ErrorCode};

/// Wire shape of the app preferences stored in `config.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub version: u32,
    pub saved_colors: Vec<String>,
    pub recent_colors: Vec<String>,
}

fn dir() -> Result<std::path::PathBuf> {
    crate::system::config_dir().ok_or_else(|| {
        internal_key(
            "errors.config.dirUnavailable",
            "cannot resolve the config directory",
        )
    })
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> AppSettings {
    let (saved_colors, recent_colors) = state.profiles.colors();
    AppSettings {
        version: 1,
        saved_colors,
        recent_colors,
    }
}

/// Store the picker colours in `config.json` and return what was kept after validation.
#[tauri::command]
pub fn update_app_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings> {
    state
        .profiles
        .set_colors(&settings.saved_colors, &settings.recent_colors)?;
    Ok(get_app_settings(state))
}

/// Absolute path of the config directory (`%APPDATA%\zerorgb`, holds `config.json`).
#[tauri::command]
pub fn config_dir_path() -> Result<String> {
    Ok(dir()?.display().to_string())
}

/// Open the config directory in the system file manager (created first if missing).
#[tauri::command]
pub fn open_config_dir() -> Result<()> {
    let dir = dir()?;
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

#[derive(Serialize)]
pub struct OnboardingView {
    #[serde(flatten)]
    pub state: Onboarding,
    /// The guide is never opened on its own after a minimized start.
    pub minimized: bool,
}

#[tauri::command]
pub fn get_onboarding(
    state: State<'_, AppState>,
    minimized: State<'_, LaunchedMinimized>,
) -> OnboardingView {
    OnboardingView {
        state: state.profiles.onboarding(),
        minimized: minimized.0,
    }
}

#[tauri::command]
pub fn set_onboarding(state: State<'_, AppState>, onboarding: Onboarding) -> Result<()> {
    state.profiles.set_onboarding(onboarding)
}

/// Auto-profile rules and display-off lighting configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoProfileConfig {
    pub rules: Vec<AutoProfileRule>,
    pub off_on_display_sleep: bool,
}

#[tauri::command]
pub fn get_auto_profile_config(state: State<'_, AppState>) -> AutoProfileConfig {
    let (rules, off_on_display_sleep) = state.profiles.auto_profile_config();
    AutoProfileConfig {
        rules,
        off_on_display_sleep,
    }
}

#[tauri::command]
pub fn set_auto_profile_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: AutoProfileConfig,
) -> Result<AutoProfileConfig> {
    let (rules, off_on_display_sleep) = state
        .profiles
        .set_auto_profile_config(&config.rules, config.off_on_display_sleep)?;
    if state.runtime.is_some() {
        state.auto_profile.sync_rules(&app, rules.clone());
        crate::system::power::set_display_off_enabled(off_on_display_sleep);
    }
    Ok(AutoProfileConfig {
        rules,
        off_on_display_sleep,
    })
}

#[tauri::command]
pub fn list_running_processes() -> Vec<String> {
    crate::system::auto_profile::list_running_processes()
}

/// What this operating system offers; the UI leaves out the rest.
#[tauri::command]
pub fn get_platform_capabilities() -> Capabilities {
    crate::platform::CAPABILITIES
}

/// Whether auto-profile rules need an extension of the desktop, which only the user may install.
#[tauri::command]
pub async fn get_foreground_helper() -> Helper {
    crate::system::auto_profile::foreground_helper().await
}

#[tauri::command]
pub async fn install_foreground_helper() -> Result<Helper> {
    crate::system::auto_profile::install_foreground_helper()
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("GNOME extension: {e}")))
}
