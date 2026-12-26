use std::path::Path;
use tauri::State;
use zerorgb_api::ApiError;
use zerorgb_service::ProfileMeta;

use crate::state::AppState;

#[tauri::command]
pub fn profile_list(state: State<'_, AppState>) -> Vec<ProfileMeta> {
    state.service.profile_list()
}

#[tauri::command]
pub fn profile_active(state: State<'_, AppState>) -> Option<String> {
    state.service.profile_active()
}

#[tauri::command]
pub fn profile_save(
    state: State<'_, AppState>,
    name: String,
    id: Option<String>,
) -> Result<ProfileMeta, ApiError> {
    state.service.profile_save(name, id)
}

#[tauri::command]
pub fn profile_apply(state: State<'_, AppState>, id: String) -> Result<(), ApiError> {
    state.service.profile_apply(&id)
}

#[tauri::command]
pub fn profile_rename(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<ProfileMeta, ApiError> {
    state.service.profile_rename(&id, name)
}

#[tauri::command]
pub fn profile_delete(state: State<'_, AppState>, id: String) -> Result<(), ApiError> {
    state.service.profile_delete(&id)
}

#[tauri::command]
pub fn profile_import(state: State<'_, AppState>, path: String) -> Result<ProfileMeta, ApiError> {
    state.service.profile_import(Path::new(&path))
}

#[tauri::command]
pub fn profile_export(
    state: State<'_, AppState>,
    id: String,
    path: String,
) -> Result<(), ApiError> {
    state.service.profile_export(&id, Path::new(&path))
}

#[tauri::command]
pub fn config_import(state: State<'_, AppState>, path: String) -> Result<(), ApiError> {
    state.service.config_import(Path::new(&path))
}

#[tauri::command]
pub fn config_export(state: State<'_, AppState>, path: String) -> Result<(), ApiError> {
    state.service.config_export(Path::new(&path))
}
