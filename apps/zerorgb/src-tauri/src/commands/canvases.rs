//! Tauri command wrappers for saved custom LCD canvas designs, templates, and media assets.

use crate::AppState;
use std::path::Path;
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::display::CanvasLayer;
use zerorgb_core::Rgb;

pub use zerorgb_service::canvases::{
    ImportedPackageSummary, LocalDesignSummary, PreviewThumbnailRequest, SavedCanvasDesign,
    SavedCanvasSummary,
};

#[tauri::command]
pub async fn import_canvas_asset(
    state: State<'_, AppState>,
    source: String,
) -> Result<String, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.import_canvas_asset(&source))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn list_canvases(
    state: State<'_, AppState>,
) -> Result<Vec<SavedCanvasSummary>, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.list_canvases())
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn save_canvas(
    state: State<'_, AppState>,
    design: SavedCanvasDesign,
) -> Result<SavedCanvasSummary, ApiError> {
    zerorgb_service::canvases::validate_id(&design.id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.save_canvas(design))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn rename_canvas(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<SavedCanvasSummary, ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.rename_canvas(&id, &name))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn duplicate_canvas(
    state: State<'_, AppState>,
    id: String,
    new_id: String,
    new_name: String,
    updated_at: u64,
) -> Result<SavedCanvasSummary, ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    zerorgb_service::canvases::validate_id(&new_id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.duplicate_canvas(&id, &new_id, new_name, updated_at)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn delete_canvas(state: State<'_, AppState>, id: String) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.delete_canvas(&id))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn apply_canvas_to_screen(
    state: State<'_, AppState>,
    device: String,
    display: String,
    id: String,
) -> Result<(), ApiError> {
    state.service.apply_canvas_to_screen(device, display, id)
}

#[tauri::command]
pub async fn preview_widget_sample(
    state: State<'_, AppState>,
    layer: CanvasLayer,
    width: u32,
    height: u32,
) -> Result<String, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.preview_widget_sample(layer, width, height)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Renders a crisp PNG thumbnail of any design/template at `max_edge` (capped at native resolution).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn preview_design_thumbnail(
    state: State<'_, AppState>,
    width: u32,
    height: u32,
    round: bool,
    background_color: Rgb,
    background: Option<String>,
    layers: Vec<CanvasLayer>,
    max_edge: Option<u32>,
) -> Result<String, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.preview_design_thumbnail(PreviewThumbnailRequest {
            width,
            height,
            round,
            background_color,
            background,
            layers,
            max_edge,
        })
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports a saved design as a `.zip` with `design.json`, image assets, and every HTML widget it uses.
#[tauri::command]
pub async fn export_canvas_zip(
    state: State<'_, AppState>,
    id: String,
    zip_path: String,
) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.export_canvas_zip(&id, Path::new(&zip_path))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports an arbitrary design (such as an instantiated template) as a `.zip`.
#[tauri::command]
pub async fn export_canvas_data_zip(
    state: State<'_, AppState>,
    design: SavedCanvasDesign,
    zip_path: String,
) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&design.id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.export_canvas_data_zip(design, Path::new(&zip_path))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports a template / design package by id as a `.zip` (with `design.json`, image assets,
/// and every HTML widget it uses).
#[tauri::command]
pub async fn export_design_template_zip(
    state: State<'_, AppState>,
    id: String,
    zip_path: String,
) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.export_design_template_zip(&id, Path::new(&zip_path))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

/// Built-in example designs plus installed/imported designs (`designs/*/design.json`).
#[tauri::command]
pub fn list_design_templates(state: State<'_, AppState>) -> Vec<serde_json::Value> {
    state.service.list_design_templates()
}

/// Import a design `.zip` into `designs/<id>` (and any bundled widgets into `widgets/<wid>`,
/// never overwriting local widgets).
#[tauri::command]
pub async fn import_design_zip(
    state: State<'_, AppState>,
    zip_path: String,
) -> Result<zerorgb_html::ImportedDesign, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.import_design_zip(Path::new(&zip_path)))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

/// Auto-detect whether a `.zip` is a widget or design package and import it as `local`.
#[tauri::command]
pub async fn import_package_zip(
    state: State<'_, AppState>,
    zip_path: String,
) -> Result<ImportedPackageSummary, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.import_package_zip(Path::new(&zip_path)))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn list_local_designs(
    state: State<'_, AppState>,
) -> Result<Vec<LocalDesignSummary>, ApiError> {
    let service = state.service.clone();
    tauri::async_runtime::spawn_blocking(move || service.list_local_designs())
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}
