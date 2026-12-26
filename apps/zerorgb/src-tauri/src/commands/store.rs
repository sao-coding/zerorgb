//! Plugin store Tauri command wrappers delegating to [`zerorgb_service::store`].

use std::sync::Arc;
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
pub use zerorgb_service::store::StoreSettingsView;
use zerorgb_store::{
    IndexView, InstallDesignOutcome, InstalledRecord, InstalledView, Recommendation, Store,
    StoreSettings, UpdateInfo,
};

use crate::state::AppState;

/// Managed state: the store shared by the commands and the startup check.
pub struct StoreState(pub Arc<Store>);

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
pub async fn store_index(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
    refresh: bool,
) -> Result<IndexView, ApiError> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_index(&store, &rt, refresh)).await
}

/// Plugins with a newer, compatible version in the cached index.
#[tauri::command]
pub async fn store_updates(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
) -> Result<Vec<UpdateInfo>, ApiError> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_updates(&store, &rt)).await
}

/// Plugged-in devices that a store plugin would drive but that have no working plugin. Never
/// installs anything.
#[tauri::command]
pub async fn store_recommendations(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
) -> Result<Vec<Recommendation>, ApiError> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_recommendations(&store, &rt)).await
}

/// Download, verify and install `id`, then reload plugins.
#[tauri::command]
pub async fn store_install(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
    id: String,
) -> Result<InstalledRecord, ApiError> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_install(&store, &rt, &id)).await
}

/// Remove a store-installed plugin (never a bundled one), then reload plugins.
#[tauri::command]
pub async fn store_uninstall(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
    id: String,
) -> Result<(), ApiError> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_uninstall(&store, &rt, &id)).await
}

/// Every loaded plugin with where it came from and what may be done with it.
#[tauri::command]
pub async fn store_installed(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
) -> Result<Vec<InstalledView>, ApiError> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_installed(&store, &rt)).await
}

#[tauri::command]
pub fn store_get_settings(store: State<'_, StoreState>) -> StoreSettingsView {
    zerorgb_service::store::store_get_settings(&store.0)
}

#[tauri::command]
pub fn store_set_settings(
    store: State<'_, StoreState>,
    settings: StoreSettings,
) -> Result<(), ApiError> {
    zerorgb_service::store::store_set_settings(&store.0, &settings)
}

/// Download, verify and install a widget package into `AppPaths::widgets_dir/<id>`.
#[tauri::command]
pub async fn store_install_widget(
    store: State<'_, StoreState>,
    id: String,
) -> Result<InstalledRecord, ApiError> {
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_install_widget(&store, &id)).await
}

/// Remove a store-installed widget (never local or built-in).
#[tauri::command]
pub async fn store_uninstall_widget(
    store: State<'_, StoreState>,
    id: String,
) -> Result<(), ApiError> {
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_uninstall_widget(&store, &id)).await
}

/// Download, verify and install a design package and all widget packages it needs.
#[tauri::command]
pub async fn store_install_design(
    store: State<'_, StoreState>,
    id: String,
) -> Result<InstallDesignOutcome, ApiError> {
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_install_design(&store, &id)).await
}

/// Remove a store-installed design (never local or built-in).
#[tauri::command]
pub async fn store_uninstall_design(
    store: State<'_, StoreState>,
    id: String,
) -> Result<(), ApiError> {
    let store = store.0.clone();
    blocking(move || zerorgb_service::store::store_uninstall_design(&store, &id)).await
}
