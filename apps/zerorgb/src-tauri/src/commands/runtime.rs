use base64::Engine as _;
use tauri::{AppHandle, State};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::display::{DisplayMode, FitMode};

use crate::profiles::{affected_devices, emit_device_states};
use crate::state::AppState;

/// Maximum file size allowed for client-side media preview (32 MiB).
const MAX_MEDIA_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;

#[tauri::command]
pub fn query(state: State<'_, AppState>, q: Query) -> Result<Response, ApiError> {
    state.runtime()?.query(q)
}

#[tauri::command]
pub fn execute(
    app: AppHandle,
    state: State<'_, AppState>,
    mut cmd: Command,
) -> Result<(), ApiError> {
    if let Command::SetDisplay { state, .. } = &mut cmd {
        zerorgb_service::assets::resolve_mode_asset_paths(
            &crate::system::app_paths(),
            &mut state.mode,
        );
    }
    let rt = state.runtime()?;
    let devices = affected_devices(&cmd);
    let res = rt.execute(cmd, Origin::Ui);
    // The runtime emits `state_changed` on most successes, but not for no-op settings changes
    // and nothing on failure; re-emit the real snapshot so the UI never keeps a stale view.
    emit_device_states(&app, rt, &devices);
    res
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
    let runtime = state.runtime()?.clone();
    let id = zerorgb_core::DeviceId(device);
    tauri::async_runtime::spawn_blocking(move || runtime.read_direct(&id, &zone))
        .await
        .map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.device.readColorsFailed",
                e.to_string(),
            )
            .with_param("detail", e.to_string())
        })?
        .map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.device.readColorsFailed",
                e.to_string(),
            )
            .with_param("detail", e.to_string())
        })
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
    let runtime = state.runtime()?;
    let Response::Devices(devices) = runtime.query(Query::Devices)? else {
        return Err(ApiError::with_key(
            ErrorCode::Internal,
            "errors.runtime.unexpectedResponse",
            "unexpected response",
        ));
    };
    let info = devices
        .iter()
        .find(|d| d.info.id.as_str() == device)
        .and_then(|d| d.info.displays.iter().find(|x| x.id == display))
        .cloned()
        .ok_or_else(|| {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.display.notFound",
                format!("no such display: {device}#{display}"),
            )
            .with_param("device", device)
            .with_param("display", display)
        })?;
    let sensors = std::sync::Arc::clone(runtime.sensors());
    let widgets_dir = runtime.config().widgets_dir.clone();
    let mut mode = mode;
    if let Some(m) = mode.as_mut() {
        zerorgb_service::assets::resolve_mode_asset_paths(&crate::system::app_paths(), m);
    }
    let png = tauri::async_runtime::spawn_blocking(move || {
        if let Some(mode) = mode.as_ref().filter(|m| {
            matches!(
                m,
                DisplayMode::Gauge { .. } | DisplayMode::Panel { .. } | DisplayMode::Canvas { .. }
            )
        }) {
            if let Some(png) = zerorgb_runtime::preview_live_png_in(
                &sensors,
                &info,
                mode,
                rotation,
                max_edge,
                widgets_dir.as_deref(),
            )? {
                return Ok(png);
            }
        }
        zerorgb_display::render_preview_png(
            &info,
            std::path::Path::new(&path),
            fit,
            rotation,
            max_edge,
        )
    })
    .await
    .map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.display.renderFailed",
            e.to_string(),
        )
        .with_param("detail", e.to_string())
    })?
    .map_err(|e| {
        ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.display.renderFailed",
            e.to_string(),
        )
        .with_param("detail", e.to_string())
    })?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

#[tauri::command]
pub async fn read_media_preview(path: String) -> Result<tauri::ipc::Response, String> {
    let p = zerorgb_service::assets::resolve_managed_asset_path(&crate::system::app_paths(), &path)
        .unwrap_or_else(|| std::path::PathBuf::from(&path));
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif") {
        return Err("unsupported".to_owned());
    }
    let meta = tokio::fs::metadata(&p).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "missing".to_owned()
        } else {
            format!("io:{e}")
        }
    })?;
    if !meta.is_file() {
        return Err("not_file".to_owned());
    }
    if meta.len() > MAX_MEDIA_PREVIEW_BYTES {
        return Err("too_large".to_owned());
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || std::fs::read(&p))
        .await
        .map_err(|e| format!("io:{e}"))?
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "missing".to_owned()
            } else {
                format!("io:{e}")
            }
        })?;
    if bytes.len() as u64 > MAX_MEDIA_PREVIEW_BYTES {
        return Err("too_large".to_owned());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn startup_error(state: State<'_, AppState>) -> Option<String> {
    state.startup_error.clone()
}
