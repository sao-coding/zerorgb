use tauri::State;
use zerorgb_api::ApiError;
pub use zerorgb_service::openrgb::{OpenRgbConfig, OpenRgbInfo};

use crate::state::AppState;

#[tauri::command]
pub fn get_openrgb_server(state: State<'_, AppState>) -> OpenRgbInfo {
    state.service.get_openrgb_server()
}

#[tauri::command]
pub fn set_openrgb_server_config(
    state: State<'_, AppState>,
    config: OpenRgbConfig,
) -> Result<OpenRgbInfo, ApiError> {
    state.service.set_openrgb_server_config(config)
}
