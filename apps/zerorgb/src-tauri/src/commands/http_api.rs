use tauri::State;
use zerorgb_api::{ApiError, Origin};
pub use zerorgb_service::http_api::{HttpApiInfo, HttpConfig, HttpStatus};

use crate::state::AppState;

#[tauri::command]
pub fn get_http_api(state: State<'_, AppState>) -> HttpApiInfo {
    state.service.get_http_api()
}

/// Saves the settings; the first time the API is enabled a token is generated.
#[tauri::command]
pub fn set_http_api_config(
    state: State<'_, AppState>,
    config: HttpConfig,
) -> Result<HttpApiInfo, ApiError> {
    state.service.set_http_api_config(config, Origin::Ui)
}

/// Replaces the token; clients using the old one are locked out immediately.
#[tauri::command]
pub fn regenerate_http_token(state: State<'_, AppState>) -> Result<String, ApiError> {
    state.service.regenerate_http_token()
}

#[tauri::command]
pub fn get_http_api_status(state: State<'_, AppState>) -> HttpStatus {
    state.service.get_http_api_status()
}
