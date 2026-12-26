//! Tauri command wrappers for HTML/CSS widgets (`widgets/`), the code editor, and live preview.

use crate::{system, AppState};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_html::{Diagnostic, TemplateContext, WidgetManifest};
use zerorgb_runtime::HtmlEngineStatus;
use zerorgb_service::html_widgets::HtmlPreviewRequest;

pub const HTML_ENGINE_EVENT: &str = "zerorgb://html-engine";

pub use zerorgb_service::html_widgets::{HtmlPreviewResult, HtmlWidgetSource, HtmlWidgetSummary};

#[tauri::command]
pub async fn list_html_widgets(
    state: State<'_, AppState>,
    store: State<'_, super::store::StoreState>,
) -> Result<Vec<HtmlWidgetSummary>, ApiError> {
    let paths = system::app_paths();
    let rt = state.runtime.clone();
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        Ok(zerorgb_service::html_widgets::list_html_widgets(
            &paths,
            rt.as_ref().map(|r| r.sensors().as_ref()),
            &store,
        ))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn get_html_widget(id: String) -> Result<HtmlWidgetSource, ApiError> {
    zerorgb_service::html_widgets::get_html_widget(&system::app_paths(), &id)
}

#[tauri::command]
pub async fn save_html_widget(
    store: State<'_, super::store::StoreState>,
    manifest: WidgetManifest,
    html: String,
    css: String,
) -> Result<Vec<Diagnostic>, ApiError> {
    let paths = system::app_paths();
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::html_widgets::save_html_widget(&paths, &store, manifest, html, css)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn create_html_widget(
    id: String,
    name: String,
    example_id: Option<String>,
) -> Result<WidgetManifest, ApiError> {
    zerorgb_service::html_widgets::create_html_widget(&system::app_paths(), id, name, example_id)
}

#[tauri::command]
pub async fn import_html_widget(
    store: State<'_, super::store::StoreState>,
    zip_path: String,
) -> Result<WidgetManifest, ApiError> {
    let paths = system::app_paths();
    let path = PathBuf::from(zip_path);
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = std::fs::read(&path).map_err(|e| {
            ApiError::with_key(
                ErrorCode::InvalidArgument,
                "errors.html.invalidZip",
                e.to_string(),
            )
        })?;
        zerorgb_service::html_widgets::import_html_widget_bytes(&paths, &store, &bytes)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn export_html_widget(id: String, zip_path: String) -> Result<(), ApiError> {
    let paths = system::app_paths();
    let out = PathBuf::from(zip_path);
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = zerorgb_service::html_widgets::export_html_widget_bytes(&paths, &id)?;
        std::fs::write(&out, bytes).map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.html.renderFailed",
                e.to_string(),
            )
        })
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_html_widget(id: String) -> Result<(), ApiError> {
    zerorgb_service::html_widgets::delete_html_widget(&system::app_paths(), &id)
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
    let paths = system::app_paths();
    let rt = state.runtime.clone();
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
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::html_widgets::preview_html(
            &paths,
            rt.as_ref().map(|r| r.sensors().as_ref()),
            req,
        )
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn html_context_sample(state: State<'_, AppState>) -> Result<TemplateContext, ApiError> {
    Ok(zerorgb_service::html_widgets::html_context_sample(
        state.runtime.as_ref().map(|r| r.sensors().as_ref()),
    ))
}

#[tauri::command]
pub async fn html_engine_status() -> Result<HtmlEngineStatus, ApiError> {
    tauri::async_runtime::spawn_blocking(zerorgb_service::html_widgets::html_engine_status)
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))
}

#[derive(Clone, Serialize)]
struct EngineProgress {
    downloaded: u64,
    total: Option<u64>,
}

fn dir_is_writable(dir: &std::path::Path) -> bool {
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
pub async fn html_engine_download(app: AppHandle) -> Result<HtmlEngineStatus, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = pick_engine_install_path();
        zerorgb_service::html_widgets::html_engine_download(&target, |p| {
            let _ = app.emit(
                HTML_ENGINE_EVENT,
                EngineProgress {
                    downloaded: p.downloaded,
                    total: p.total,
                },
            );
        })
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}
