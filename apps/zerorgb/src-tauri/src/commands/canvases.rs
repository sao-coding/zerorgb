//! Tauri command wrappers for saved custom LCD canvas designs, templates, and media assets.

use crate::{system, AppState};
use std::path::PathBuf;
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::display::CanvasLayer;
use zerorgb_core::Rgb;

pub use zerorgb_service::canvases::{
    ImportedPackageSummary, LocalDesignSummary, SavedCanvasDesign, SavedCanvasSummary,
};

#[tauri::command]
pub async fn import_canvas_asset(source: String) -> Result<String, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::assets::import_canvas_asset_from_path(&system::app_paths(), &source)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn list_canvases() -> Result<Vec<SavedCanvasSummary>, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::list_canvases(&system::app_paths())
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn save_canvas(design: SavedCanvasDesign) -> Result<SavedCanvasSummary, ApiError> {
    zerorgb_service::canvases::validate_id(&design.id)?;
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::save_canvas(&system::app_paths(), design)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn rename_canvas(id: String, name: String) -> Result<SavedCanvasSummary, ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::rename_canvas(&system::app_paths(), &id, &name)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn duplicate_canvas(
    id: String,
    new_id: String,
    new_name: String,
    updated_at: u64,
) -> Result<SavedCanvasSummary, ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    zerorgb_service::canvases::validate_id(&new_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::duplicate_canvas(
            &system::app_paths(),
            &id,
            &new_id,
            new_name,
            updated_at,
        )
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn delete_canvas(id: String) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::delete_canvas(&system::app_paths(), &id)
    })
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
    let runtime = state.runtime()?;
    zerorgb_service::canvases::apply_canvas_to_screen(
        &system::app_paths(),
        runtime.as_ref(),
        device,
        display,
        &id,
    )
}

#[tauri::command]
pub async fn preview_widget_sample(
    layer: CanvasLayer,
    width: u32,
    height: u32,
) -> Result<String, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::preview_widget_sample(&system::app_paths(), layer, width, height)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Renders a crisp PNG thumbnail of any design/template at `max_edge` (capped at native resolution).
#[tauri::command]
pub async fn preview_design_thumbnail(
    width: u32,
    height: u32,
    round: bool,
    background_color: Rgb,
    background: Option<String>,
    layers: Vec<CanvasLayer>,
    max_edge: Option<u32>,
) -> Result<String, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::preview_design_thumbnail(
            &system::app_paths(),
            zerorgb_service::canvases::PreviewThumbnailRequest {
                width,
                height,
                round,
                background_color,
                background,
                layers,
                max_edge,
            },
        )
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports a saved design as a `.zip` with `design.json`, image assets, and every HTML widget it uses.
#[tauri::command]
pub async fn export_canvas_zip(id: String, zip_path: String) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = zerorgb_service::canvases::export_canvas_zip_bytes(&system::app_paths(), &id)?;
        std::fs::write(&zip_path, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports an arbitrary design (such as an instantiated template) as a `.zip`.
#[tauri::command]
pub async fn export_canvas_data_zip(
    design: SavedCanvasDesign,
    zip_path: String,
) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&design.id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let bytes =
            zerorgb_service::canvases::export_canvas_data_zip_bytes(&system::app_paths(), design)?;
        std::fs::write(&zip_path, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports a template / design package by id as a `.zip` (with `design.json`, image assets,
/// and every HTML widget it uses).
#[tauri::command]
pub async fn export_design_template_zip(id: String, zip_path: String) -> Result<(), ApiError> {
    zerorgb_service::canvases::validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let bytes =
            zerorgb_service::canvases::export_design_template_zip_bytes(&system::app_paths(), &id)?;
        std::fs::write(&zip_path, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

/// Built-in example designs plus installed/imported designs (`designs/*/design.json`).
#[tauri::command]
pub fn list_design_templates() -> Vec<serde_json::Value> {
    zerorgb_service::canvases::list_design_templates(&system::app_paths())
}

/// Import a design `.zip` into `designs/<id>` (and any bundled widgets into `widgets/<wid>`,
/// never overwriting local widgets).
#[tauri::command]
pub async fn import_design_zip(
    store: State<'_, super::store::StoreState>,
    zip_path: String,
) -> Result<zerorgb_html::ImportedDesign, ApiError> {
    let paths = system::app_paths();
    let path = PathBuf::from(zip_path);
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = std::fs::read(&path)
            .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
        zerorgb_service::canvases::import_design_zip_bytes(&paths, &store, &bytes)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

/// Auto-detect whether a `.zip` is a widget or design package and import it as `local`.
#[tauri::command]
pub async fn import_package_zip(
    store: State<'_, super::store::StoreState>,
    zip_path: String,
) -> Result<ImportedPackageSummary, ApiError> {
    let paths = system::app_paths();
    let path = PathBuf::from(zip_path);
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = std::fs::read(&path)
            .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
        zerorgb_service::canvases::import_package_zip_bytes(&paths, &store, &bytes)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn list_local_designs(
    store: State<'_, super::store::StoreState>,
) -> Result<Vec<LocalDesignSummary>, ApiError> {
    let paths = system::app_paths();
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        zerorgb_service::canvases::list_local_designs(&paths, &store)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}
