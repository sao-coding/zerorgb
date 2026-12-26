//! Plugin store Tauri command wrappers delegating to [`zerorgb_service::ProfileService`].

use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
pub use zerorgb_service::store::StoreSettingsView;
use zerorgb_store::{
    IndexView, InstallDesignOutcome, InstalledRecord, InstalledView, Recommendation, StoreSettings,
    UpdateInfo,
};

use crate::state::AppState;

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// The store index with installed state, compatibility, matched devices, recommendations and
/// updates. `refresh = true` fetches and verifies a fresh index (falling back to the verified
/// cache offline); `false` uses the cache only (`errors.store.not_found` when there is none).
#[tauri::command]
pub async fn store_index(state: State<'_, AppState>, refresh: bool) -> Result<IndexView, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_index(refresh)).await
}

/// Plugins with a newer, compatible version in the cached index.
#[tauri::command]
pub async fn store_updates(state: State<'_, AppState>) -> Result<Vec<UpdateInfo>, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_updates()).await
}

/// Plugged-in devices that a store plugin would drive but that have no working plugin. Never
/// installs anything.
#[tauri::command]
pub async fn store_recommendations(
    state: State<'_, AppState>,
) -> Result<Vec<Recommendation>, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_recommendations()).await
}

/// Download, verify and install `id`, then reload plugins.
#[tauri::command]
pub async fn store_install(
    state: State<'_, AppState>,
    id: String,
) -> Result<InstalledRecord, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_install(&id)).await
}

/// Remove a store-installed plugin (never a bundled one), then reload plugins.
#[tauri::command]
pub async fn store_uninstall(state: State<'_, AppState>, id: String) -> Result<(), ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_uninstall(&id)).await
}

/// Every loaded plugin with where it came from and what may be done with it.
#[tauri::command]
pub async fn store_installed(state: State<'_, AppState>) -> Result<Vec<InstalledView>, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_installed()).await
}

#[tauri::command]
pub fn store_get_settings(state: State<'_, AppState>) -> StoreSettingsView {
    state.service.store_get_settings()
}

#[tauri::command]
pub fn store_set_settings(
    state: State<'_, AppState>,
    settings: StoreSettings,
) -> Result<(), ApiError> {
    state.service.store_set_settings(&settings)
}

/// Download, verify and install a widget package into `AppPaths::widgets_dir/<id>`.
#[tauri::command]
pub async fn store_install_widget(
    state: State<'_, AppState>,
    id: String,
) -> Result<InstalledRecord, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_install_widget(&id)).await
}

/// Remove a store-installed widget (never local or built-in).
#[tauri::command]
pub async fn store_uninstall_widget(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_uninstall_widget(&id)).await
}

/// Download, verify and install a design package and all widget packages it needs.
#[tauri::command]
pub async fn store_install_design(
    state: State<'_, AppState>,
    id: String,
) -> Result<InstallDesignOutcome, ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_install_design(&id)).await
}

/// Remove a store-installed design (never local or built-in).
#[tauri::command]
pub async fn store_uninstall_design(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), ApiError> {
    let service = state.service.clone();
    blocking(move || service.store_uninstall_design(&id)).await
}
