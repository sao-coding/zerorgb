//! App updates through the official `tauri-plugin-updater` (docs/plugin-store.md "App updates").
//!
//! * Installed (NSIS) build: check, download with progress, then "install and restart". Sends
//!   `Shutdown` to `zerorgb daemon` and waits for it to exit so files are unlocked and devices
//!   restore state before the installer replaces the binaries.
//! * Portable build (no `uninstall.exe` beside the executable, see `platform::is_portable`): only
//!   reports that a newer version exists, with a link to the release page. Never replaces files.
//! * Linux: the deb, rpm and AppImage packages update like the NSIS build (deb and rpm ask for the
//!   administrator password); any other copy of the program counts as portable.
//! * Skipped-version storage is persisted via daemon RPC (`app_update_skip` /
//!   `app_update_skipped_version`).

use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use zerorgb_api::{ApiError, ErrorCode};

use crate::platform;
use crate::state::AppState;

pub const APP_UPDATE_EVENT: &str = "zerorgb://app-update";
/// Value of `plugins.updater.pubkey` in tauri.conf.json until the owner generates a key pair.
pub const PUBKEY_PLACEHOLDER: &str = "REPLACE_WITH_TAURI_UPDATER_PUBKEY";
const RELEASES_URL: &str = "https://github.com/sao-coding/zerorgb/releases";

#[derive(Default)]
pub struct AppUpdateState {
    found: Mutex<Option<Update>>,
    bytes: Mutex<Option<Vec<u8>>>,
}

/// Has the owner replaced the placeholder updater key?
pub fn is_configured(app: &AppHandle) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .is_some_and(|k| !k.trim().is_empty() && k.trim() != PUBKEY_PLACEHOLDER)
}

#[derive(Serialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub portable: bool,
    pub configured: bool,
    pub releases_url: String,
    pub skipped_version: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct AvailableUpdate {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
    pub release_url: String,
    /// The installer is downloaded and verified, ready for "install and restart".
    pub downloaded: bool,
}

#[derive(Clone, Serialize)]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

fn fetch_release_notes(version: &str) -> Option<String> {
    let url = format!("https://api.github.com/repos/sao-coding/zerorgb/releases/tags/v{version}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .into();
    let mut resp = agent
        .get(&url)
        .header("User-Agent", "zerorgb")
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    let body = resp.body_mut().read_to_string().ok()?;
    let json: serde_json::Value = serde_json::from_str(&body).ok()?;
    json["body"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

async fn available_async(update: &Update, downloaded: bool) -> AvailableUpdate {
    let mut notes = update.body.clone().filter(|b| !b.trim().is_empty());
    if notes.is_none() {
        let ver = update.version.clone();
        notes = tauri::async_runtime::spawn_blocking(move || fetch_release_notes(&ver))
            .await
            .ok()
            .flatten();
    }
    AvailableUpdate {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes,
        date: update.date.map(|d| d.to_string()),
        release_url: format!("{RELEASES_URL}/tag/v{}", update.version),
        downloaded,
    }
}

#[tauri::command]
pub async fn app_update_info(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppUpdateInfo, ApiError> {
    let skipped_version = state
        .daemon
        .call("app_update_skipped_version", serde_json::json!({}))
        .await
        .ok()
        .and_then(|v| serde_json::from_value::<Option<String>>(v).ok())
        .flatten();
    Ok(AppUpdateInfo {
        current_version: app.package_info().version.to_string(),
        portable: platform::is_portable(),
        configured: is_configured(&app),
        releases_url: RELEASES_URL.to_owned(),
        skipped_version,
    })
}

#[tauri::command]
pub async fn app_update_skip(
    state: State<'_, AppState>,
    version: Option<String>,
) -> Result<(), ApiError> {
    state
        .daemon
        .call("app_update_skip", serde_json::json!({ "version": version }))
        .await
        .map(|_| ())
}

/// Ask the update endpoint for a newer version.
pub async fn check(app: &AppHandle) -> Result<Option<AvailableUpdate>, ApiError> {
    if !is_configured(app) {
        return Err(ApiError::with_key(
            ErrorCode::Internal,
            "errors.appUpdate.not_configured",
            "updates are not configured (no updater public key in this build)",
        ));
    }
    let state = app.state::<AppUpdateState>();
    let updater = app.updater().map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.appUpdate.updater",
            e.to_string(),
        )
        .with_param("detail", e.to_string())
    })?;
    let found = updater.check().await.map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.appUpdate.network",
            e.to_string(),
        )
        .with_param("detail", e.to_string())
    })?;
    *state.bytes.lock().unwrap() = None;
    let out = match found.as_ref() {
        Some(u) => Some(available_async(u, false).await),
        None => None,
    };
    *state.found.lock().unwrap() = found;
    Ok(out)
}

#[tauri::command]
pub async fn app_update_check(app: AppHandle) -> Result<Option<AvailableUpdate>, ApiError> {
    check(&app).await
}

/// Download and verify the installer (installed builds only), emitting `zerorgb://app-update`
/// progress events `{downloaded, total}`.
#[tauri::command]
pub async fn app_update_download(
    app: AppHandle,
    state: State<'_, AppUpdateState>,
) -> Result<AvailableUpdate, ApiError> {
    if platform::is_portable() {
        return Err(ApiError::with_key(
            ErrorCode::Unsupported,
            "errors.appUpdate.portable",
            "this is a portable copy: download the new version from the release page",
        ));
    }
    let update = state.found.lock().unwrap().clone().ok_or_else(|| {
        ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.appUpdate.no_update",
            "check for updates first",
        )
    })?;
    let mut downloaded: u64 = 0;
    let handle = app.clone();
    let bytes = update
        .download(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ = handle.emit(APP_UPDATE_EVENT, Progress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.appUpdate.network",
                e.to_string(),
            )
            .with_param("detail", e.to_string())
        })?;
    *state.bytes.lock().unwrap() = Some(bytes);
    Ok(available_async(&update, true).await)
}

/// Send `Shutdown` to `zerorgb daemon` and wait for it to exit so files are unlocked and devices
/// restore their state, then start the installer.
#[tauri::command]
pub async fn app_update_install(
    app: AppHandle,
    app_state: State<'_, AppState>,
    state: State<'_, AppUpdateState>,
) -> Result<(), ApiError> {
    if platform::is_portable() {
        return Err(ApiError::with_key(
            ErrorCode::Unsupported,
            "errors.appUpdate.portable",
            "portable copies are never replaced in place",
        ));
    }
    let update = state.found.lock().unwrap().clone().ok_or_else(|| {
        ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.appUpdate.no_update",
            "check for updates first",
        )
    })?;
    let bytes = state.bytes.lock().unwrap().take().ok_or_else(|| {
        ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.appUpdate.not_downloaded",
            "download the update first",
        )
    })?;

    if let Err(e) = app_state.daemon.shutdown_and_wait().await {
        tracing::warn!(
            "failed to stop daemon cleanly before update install: {}",
            e.message
        );
    }

    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match update.install(&bytes) {
            Ok(()) => tracing::info!("update installed; restarting the app"),
            Err(e) => tracing::error!("update install failed: {e}; restarting the app"),
        }
        platform::restart(&handle)
    })
    .await
    .map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.appUpdate.internal",
            e.to_string(),
        )
        .with_param("detail", e.to_string())
    })?;
    Ok(())
}
