use tauri::{AppHandle, State};
use zerorgb_api::ApiError;
use zerorgb_service::i18n::{self, Catalog};

use crate::state::AppState;
use crate::system;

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
pub fn i18n_set_locale(
    app: AppHandle,
    state: State<'_, AppState>,
    tag: String,
) -> Result<(), ApiError> {
    state.service.set_locale(&tag)?;
    system::set_tray_language(&app, Some(&tag));
    Ok(())
}

/// Relabel the tray for the language the UI resolved (e.g. from the OS) without persisting it.
#[tauri::command]
pub fn i18n_apply_tray(app: AppHandle, tag: String) -> Result<(), ApiError> {
    i18n::validate_tag(&tag)?;
    system::set_tray_language(&app, Some(&tag));
    Ok(())
}
