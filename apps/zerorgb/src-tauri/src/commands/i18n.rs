use tauri::State;
use zerorgb_api::ApiError;
use zerorgb_service::i18n::Catalog;

use crate::state::AppState;

/// Scan user and plugin locale files now (no caching, so edits show up after a reload).
#[tauri::command]
pub fn i18n_catalog(state: State<'_, AppState>) -> Catalog {
    state.service.i18n_catalog()
}

#[tauri::command]
pub fn i18n_get_locale(state: State<'_, AppState>) -> Option<String> {
    state.service.get_locale()
}

#[tauri::command]
pub fn i18n_set_locale(state: State<'_, AppState>, tag: String) -> Result<(), ApiError> {
    state.service.set_locale(&tag)
}

/// Relabel the tray for the language the UI resolved (e.g. from the OS) without persisting it.
#[tauri::command]
pub fn i18n_apply_tray(state: State<'_, AppState>, tag: String) -> Result<(), ApiError> {
    state.service.apply_tray_locale(&tag)
}
