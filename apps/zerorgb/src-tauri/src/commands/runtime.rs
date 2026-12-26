use crate::state::AppState;
use tauri::State;
use zerorgb_api::{ApiError, Command, ErrorCode, Origin, Query, Response};
use zerorgb_core::display::{DisplayMode, FitMode};
use zerorgb_service::DisplayPreviewRequest;

#[tauri::command]
pub fn query(state: State<'_, AppState>, q: Query) -> Result<Response, ApiError> {
    state.service.query(q)
}

#[tauri::command]
pub fn execute(state: State<'_, AppState>, cmd: Command) -> Result<(), ApiError> {
    state.service.execute(cmd, Origin::Ui)
}

/// The colours a device currently shows for the keys of a zone, read from the hardware (one hex
/// colour per LED), to seed the per-key editor. `None` when the device cannot say or cannot be
/// reached right now. Runs on a blocking thread: a radio device can take a few seconds.
#[tauri::command]
pub async fn read_zone_colors(
    state: State<'_, AppState>,
    device: String,
    zone: String,
) -> Result<Option<Vec<zerorgb_core::Rgb>>, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.read_zone_colors(&device, &zone))
        .await
        .map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.device.readColorsFailed",
                e.to_string(),
            )
            .with_param("detail", e.to_string())
        })?
}

/// Data-URL PNG preview of what a screen will show for the media file `path` (the runtime's own
/// pipeline: rotation, fit mode and panel aspect ratio applied; first frame of a GIF). When `mode`
/// is a gauge, panel or canvas, that mode is drawn with the current (or example) sensor readings.
/// Renders at native screen resolution (or downscaled with `Lanczos3` to `max_edge`, never upscaling).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn display_preview(
    state: State<'_, AppState>,
    device: String,
    display: String,
    path: String,
    fit: FitMode,
    rotation: u16,
    mode: Option<DisplayMode>,
    max_edge: Option<u32>,
) -> Result<String, ApiError> {
    let service = state.service.clone();
    let req = DisplayPreviewRequest {
        device,
        display,
        path,
        fit,
        rotation,
        mode,
        max_edge,
    };
    tauri::async_runtime::spawn_blocking(move || service.display_preview(req))
        .await
        .map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.display.renderFailed",
                e.to_string(),
            )
            .with_param("detail", e.to_string())
        })?
}

#[tauri::command]
pub async fn read_media_preview(
    state: State<'_, AppState>,
    path: String,
) -> Result<tauri::ipc::Response, ApiError> {
    let paths = state.service.paths().clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::assets::read_media_preview(&paths, &path)
    })
    .await
    .map_err(|e| {
        ApiError::with_key(ErrorCode::Internal, "errors.media.io", e.to_string())
            .with_param("detail", e.to_string())
    })??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn startup_error(state: State<'_, AppState>) -> Option<String> {
    state.service.startup_error()
}
