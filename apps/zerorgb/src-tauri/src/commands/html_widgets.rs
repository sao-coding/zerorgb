//! Tauri command wrappers for HTML/CSS widgets (`widgets/`), the code editor, and live preview.

use crate::{system, AppState};
use std::path::{Path, PathBuf};
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_html::{Diagnostic, TemplateContext, WidgetManifest};
use zerorgb_runtime::HtmlEngineStatus;
use zerorgb_service::html_widgets::HtmlPreviewRequest;

pub use zerorgb_service::html_widgets::{HtmlPreviewResult, HtmlWidgetSource, HtmlWidgetSummary};

#[tauri::command]
pub async fn list_html_widgets(
    state: State<'_, AppState>,
) -> Result<Vec<HtmlWidgetSummary>, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(service.list_html_widgets()))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn get_html_widget(
    state: State<'_, AppState>,
    id: String,
) -> Result<HtmlWidgetSource, ApiError> {
    state.service.get_html_widget(&id)
}

#[tauri::command]
pub async fn save_html_widget(
    state: State<'_, AppState>,
    manifest: WidgetManifest,
    html: String,
    css: String,
) -> Result<Vec<Diagnostic>, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.save_html_widget(manifest, html, css))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn create_html_widget(
    state: State<'_, AppState>,
    id: String,
    name: String,
    example_id: Option<String>,
) -> Result<WidgetManifest, ApiError> {
    state.service.create_html_widget(id, name, example_id)
}

#[tauri::command]
pub async fn import_html_widget(
    state: State<'_, AppState>,
    zip_path: String,
) -> Result<WidgetManifest, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.import_html_widget(Path::new(&zip_path)))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn export_html_widget(
    state: State<'_, AppState>,
    id: String,
    zip_path: String,
) -> Result<(), ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.export_html_widget(&id, Path::new(&zip_path))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_html_widget(state: State<'_, AppState>, id: String) -> Result<(), ApiError> {
    state.service.delete_html_widget(&id)
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn preview_html(
    state: State<'_, AppState>,
    widget_id: Option<String>,
    html: Option<String>,
    css: Option<String>,
    manifest: Option<WidgetManifest>,
    params: Option<serde_json::Map<String, serde_json::Value>>,
    width: u32,
    height: u32,
    round: bool,
    time_ms: Option<u64>,
) -> Result<HtmlPreviewResult, ApiError> {
    let service = state.service.clone();
    let req = HtmlPreviewRequest {
        widget_id,
        html,
        css,
        manifest,
        params,
        width,
        height,
        round,
        time_ms,
    };
    tauri::async_runtime::spawn_blocking(move || service.preview_html(req))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn html_context_sample(state: State<'_, AppState>) -> Result<TemplateContext, ApiError> {
    Ok(state.service.html_context_sample())
}

#[tauri::command]
pub async fn html_engine_status(state: State<'_, AppState>) -> Result<HtmlEngineStatus, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.html_engine_status())
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))
}

fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".zerorgb-write-test-{}", std::process::id()));
    if std::fs::write(&probe, b"ok").is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

fn pick_engine_install_path() -> PathBuf {
    if let Some(sibling) = zerorgb_runtime::html_sidecar::sibling_engine_path() {
        if let Some(parent) = sibling.parent() {
            if (crate::platform::is_portable() || sibling.is_file()) && dir_is_writable(parent) {
                return sibling;
            }
        }
    }
    let dir = system::app_paths().bin_dir;
    dir.join(zerorgb_runtime::html_sidecar::RENDERER_EXE_NAME)
}

#[tauri::command]
pub async fn html_engine_download(
    state: State<'_, AppState>,
) -> Result<HtmlEngineStatus, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let target = pick_engine_install_path();
        service.html_engine_download(Some(&target))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}
