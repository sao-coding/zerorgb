use serde::Serialize;
use tauri::State;
use zerorgb_api::ApiError;
use zerorgb_openrgb::{ClientInfo, OpenRgbConfig, OpenRgbStatus};

use crate::error::invalid_key;
use crate::state::AppState;

#[derive(Serialize)]
pub struct OpenRgbInfo {
    pub config: OpenRgbConfig,
    pub status: OpenRgbStatus,
    pub clients: Vec<ClientInfo>,
}

fn info(state: &AppState) -> OpenRgbInfo {
    OpenRgbInfo {
        config: state.service.profiles().openrgb_config(),
        status: state.openrgb.as_ref().map_or(
            OpenRgbStatus::Disabled,
            zerorgb_openrgb::OpenRgbServerHandle::status,
        ),
        clients: state
            .openrgb
            .as_ref()
            .map(zerorgb_openrgb::OpenRgbServerHandle::clients)
            .unwrap_or_default(),
    }
}

#[tauri::command]
pub fn get_openrgb_server(state: State<'_, AppState>) -> OpenRgbInfo {
    info(&state)
}

#[tauri::command]
pub fn set_openrgb_server_config(
    state: State<'_, AppState>,
    config: OpenRgbConfig,
) -> Result<OpenRgbInfo, ApiError> {
    let config = config.normalized_and_validated().map_err(|e| {
        invalid_key("errors.openrgb.invalidConfig", e.clone()).with_param("detail", e)
    })?;
    state.service.profiles().set_openrgb_config(&config)?;
    if let Some(h) = &state.openrgb {
        h.update_config(config);
    }
    Ok(info(&state))
}
