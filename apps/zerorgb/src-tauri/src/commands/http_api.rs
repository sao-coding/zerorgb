use serde::Serialize;
use tauri::State;
use zerorgb_api::ApiError;
use zerorgb_http::{HttpConfig, HttpStatus};

use crate::error::invalid_key;
use crate::state::AppState;

#[derive(Serialize)]
pub struct HttpApiInfo {
    pub config: HttpConfig,
    pub status: HttpStatus,
    /// Present once the API has been enabled at least once.
    pub token: Option<String>,
}

fn info(state: &AppState) -> HttpApiInfo {
    HttpApiInfo {
        config: state.service.profiles().http_config(),
        status: state
            .http
            .as_ref()
            .map_or(HttpStatus::Disabled, zerorgb_http::HttpServerHandle::status),
        token: state.service.profiles().http_token(),
    }
}

#[tauri::command]
pub fn get_http_api(state: State<'_, AppState>) -> HttpApiInfo {
    info(&state)
}

/// Saves the settings; the first time the API is enabled a token is generated.
#[tauri::command]
pub fn set_http_api_config(
    state: State<'_, AppState>,
    config: HttpConfig,
) -> Result<HttpApiInfo, ApiError> {
    let config = config
        .normalized_and_validated()
        .map_err(|e| invalid_key("errors.http.invalidConfig", e.clone()).with_param("detail", e))?;
    if config.enabled {
        let token = state.service.profiles().ensure_http_token()?;
        if let Some(h) = &state.http {
            h.set_token(token);
        }
    }
    state.service.profiles().set_http_config(&config)?;
    if let Some(h) = &state.http {
        h.update_config(config);
    }
    Ok(info(&state))
}

/// Replaces the token; clients using the old one are locked out immediately.
#[tauri::command]
pub fn regenerate_http_token(state: State<'_, AppState>) -> Result<String, ApiError> {
    let token = zerorgb_http::generate_token();
    state.service.profiles().set_http_token(&token)?;
    if let Some(h) = &state.http {
        h.set_token(token.clone());
    }
    Ok(token)
}

#[tauri::command]
pub fn get_http_api_status(state: State<'_, AppState>) -> HttpStatus {
    state
        .http
        .as_ref()
        .map_or(HttpStatus::Disabled, zerorgb_http::HttpServerHandle::status)
}
