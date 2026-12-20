//! Persistence and thumbnail rendering for saved custom LCD canvas designs (`%APPDATA%\zerorgb\canvases`).

use crate::{system, AppState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use tauri::State;
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::display::{
    CanvasLayer, CanvasLayerKind, DisplayInfo, DisplayMode, DisplayShape, DisplayState, ImageFormat,
};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;
use zerorgb_display::{preview_canvas_png, CanvasKey, CanvasParams, GaugeKey};

const THUMB_MAX_EDGE: u32 = 480;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedCanvasDesign {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub round: bool,
    pub background_color: Rgb,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    pub layers: Vec<CanvasLayer>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedCanvasSummary {
    #[serde(flatten)]
    pub design: SavedCanvasDesign,
    pub thumbnail_data_url: Option<String>,
}

fn canvases_dir() -> Result<PathBuf, ApiError> {
    let base = system::config_dir()
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "config directory unavailable"))?;
    Ok(base.join("canvases"))
}

pub(crate) fn designs_dir() -> Result<PathBuf, ApiError> {
    let base = system::config_dir()
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "config directory unavailable"))?;
    Ok(base.join("designs"))
}

fn canvases_assets_dir() -> Result<PathBuf, ApiError> {
    Ok(canvases_dir()?.join("assets"))
}

fn sanitize_asset_filename(src: &Path) -> String {
    let raw = src
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("image.png");
    let sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "image.png".into()
    } else {
        sanitized
    }
}

pub(crate) fn resolve_canvas_asset_path_in(raw: &str, base_dir: &Path) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return None;
    }
    let mut comps = rel.components();
    if !matches!(comps.next(), Some(Component::Normal(c)) if c == "assets") {
        return None;
    }
    if comps.any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(base_dir.join(rel))
}

pub(crate) fn resolve_canvas_asset_path(raw: &str) -> Option<PathBuf> {
    let dir = canvases_dir().ok()?;
    resolve_canvas_asset_path_in(raw, &dir)
}

fn resolve_asset_str(raw: &str) -> PathBuf {
    resolve_canvas_asset_path(raw).unwrap_or_else(|| PathBuf::from(raw.trim()))
}

pub(crate) fn resolve_mode_asset_paths(mode: &mut DisplayMode) {
    if let DisplayMode::Canvas {
        background, layers, ..
    } = mode
    {
        if let Some(bg) = background.as_mut() {
            if let Some(p) = resolve_canvas_asset_path(bg) {
                *bg = p.to_string_lossy().into_owned();
            }
        }
        for layer in layers {
            if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
                if let Some(p) = resolve_canvas_asset_path(path) {
                    *path = p.to_string_lossy().into_owned();
                }
            }
        }
    }
}

fn resolve_saved_design_assets(design: &SavedCanvasDesign) -> SavedCanvasDesign {
    let mut resolved = design.clone();
    if let Some(bg) = resolved.background.as_mut() {
        if let Some(p) = resolve_canvas_asset_path(bg) {
            *bg = p.to_string_lossy().into_owned();
        }
    }
    for layer in &mut resolved.layers {
        if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
            if let Some(p) = resolve_canvas_asset_path(path) {
                *path = p.to_string_lossy().into_owned();
            }
        }
    }
    resolved
}

fn import_canvas_asset_into(src_raw: &str, base_dir: &Path) -> Result<String, ApiError> {
    let trimmed = src_raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "missing image path",
        ));
    }
    if resolve_canvas_asset_path_in(trimmed, base_dir).is_some_and(|p| p.is_file()) {
        return Ok(trimmed.replace('\\', "/"));
    }
    let src = Path::new(trimmed);
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif") {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "unsupported image format",
        ));
    }
    let meta = std::fs::metadata(src)
        .map_err(|e| ApiError::new(ErrorCode::NotFound, format!("asset missing: {e}")))?;
    if !meta.is_file() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "asset path is not a file",
        ));
    }
    if meta.len() > 32 * 1024 * 1024 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "image asset exceeds 32 MiB",
        ));
    }
    let bytes =
        std::fs::read(src).map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    let digest = Sha256::digest(&bytes);
    let mut hash12 = String::with_capacity(12);
    for b in &digest[..6] {
        use std::fmt::Write as _;
        let _ = write!(hash12, "{b:02x}");
    }
    let file_name = sanitize_asset_filename(src);
    let rel = format!("assets/picked/{hash12}/{file_name}");
    let dest = base_dir.join(&rel);
    if !dest.is_file() {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        }
        std::fs::write(&dest, &bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    }
    Ok(rel)
}

#[tauri::command]
pub async fn import_canvas_asset(source: String) -> Result<String, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        import_canvas_asset_into(&source, &dir)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

fn copy_asset_into(
    src_raw: &str,
    assets_dir: &Path,
    copied: &mut std::collections::HashMap<PathBuf, String>,
) -> Option<String> {
    let trimmed = src_raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let src = resolve_asset_str(trimmed);
    if !src.is_file() {
        return None;
    }
    if src.starts_with(assets_dir) {
        return Some(src.to_string_lossy().into_owned());
    }
    let canon = std::fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
    if let Some(existing) = copied.get(&canon) {
        return Some(existing.clone());
    }
    if std::fs::create_dir_all(assets_dir).is_err() {
        return None;
    }
    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("image.png");
    let mut dest = assets_dir.join(file_name);
    if dest.exists() {
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("image");
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("png");
        let mut idx = 1usize;
        while dest.exists() {
            dest = assets_dir.join(format!("{stem}_{idx}.{ext}"));
            idx += 1;
        }
    }
    std::fs::copy(&src, &dest).ok()?;
    let out = dest.to_string_lossy().into_owned();
    copied.insert(canon, out.clone());
    Some(out)
}

fn persist_design_assets(design: &mut SavedCanvasDesign, assets_dir: &Path) {
    let mut copied = std::collections::HashMap::new();
    if let Some(bg) = design.background.as_deref() {
        if let Some(persisted) = copy_asset_into(bg, assets_dir, &mut copied) {
            design.background = Some(persisted);
        }
    }
    for layer in &mut design.layers {
        if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
            if let Some(persisted) = copy_asset_into(path, assets_dir, &mut copied) {
                *path = persisted;
            }
        }
    }
}

fn collect_zip_assets(design: &mut SavedCanvasDesign) -> Vec<(String, PathBuf)> {
    let mut assets: Vec<(String, PathBuf)> = Vec::new();
    let mut mapped: std::collections::HashMap<PathBuf, String> = std::collections::HashMap::new();
    let mut used_names: std::collections::HashSet<String> = std::collections::HashSet::new();

    let mut register = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let src = resolve_asset_str(trimmed);
        if !src.is_file() {
            return None;
        }
        let canon = std::fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
        if let Some(rel) = mapped.get(&canon) {
            return Some(rel.clone());
        }
        let base = src
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("image.png");
        let sanitized: String = base
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let mut rel = format!("assets/{sanitized}");
        if used_names.contains(&rel) {
            let p = Path::new(&sanitized);
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("png");
            let mut i = 1usize;
            while used_names.contains(&rel) {
                rel = format!("assets/{stem}_{i}.{ext}");
                i += 1;
            }
        }
        used_names.insert(rel.clone());
        mapped.insert(canon, rel.clone());
        assets.push((rel.clone(), src));
        Some(rel)
    };

    if let Some(bg) = design.background.as_deref() {
        if let Some(rel) = register(bg) {
            design.background = Some(rel);
        }
    }
    for layer in &mut design.layers {
        if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
            if let Some(rel) = register(path) {
                *path = rel;
            }
        }
    }
    assets
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else if p.is_file() {
            std::fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), ApiError> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "invalid canvas design id",
        ));
    }
    Ok(())
}

fn sample_reading(sensor: &str) -> (f32, SensorUnit) {
    let k = sensor.to_ascii_lowercase();
    if k.contains("temp") {
        (67.0, SensorUnit::Celsius)
    } else if k.contains("rpm") || k.contains("fan") || k.contains("pump") {
        (1240.0, SensorUnit::Rpm)
    } else if k.contains("power") {
        (145.0, SensorUnit::Watts)
    } else if k.contains("clock") || k.contains("mhz") {
        (2450.0, SensorUnit::Mhz)
    } else if k.contains("mb") || k.contains("used") {
        (8192.0, SensorUnit::Megabytes)
    } else {
        (48.0, SensorUnit::Percent)
    }
}

fn render_thumbnail_png(
    design: &SavedCanvasDesign,
    max_edge: Option<u32>,
) -> Result<Vec<u8>, ApiError> {
    render_design_png(design, max_edge.unwrap_or(THUMB_MAX_EDGE))
}

fn render_design_png(design: &SavedCanvasDesign, max_edge: u32) -> Result<Vec<u8>, ApiError> {
    render_design_with(design, |info, params, key, overlays| {
        preview_canvas_png(info, params, 0, key, Some(max_edge), overlays, None)
    })
}

#[cfg(test)]
fn render_design_jpeg(design: &SavedCanvasDesign, max_edge: u32) -> Result<Vec<u8>, ApiError> {
    render_design_with(design, |info, params, key, overlays| {
        zerorgb_display::preview_canvas_jpeg(info, params, 0, key, max_edge, overlays)
    })
}

fn render_design_with(
    design: &SavedCanvasDesign,
    encode: impl FnOnce(
        &DisplayInfo,
        &CanvasParams,
        &CanvasKey,
        &[(usize, zerorgb_html::RgbaImage)],
    ) -> zerorgb_display::Result<Vec<u8>>,
) -> Result<Vec<u8>, ApiError> {
    let design = &resolve_saved_design_assets(design);
    let info = DisplayInfo {
        id: "preview".into(),
        name: "Preview".into(),
        width: design.width.max(16),
        height: design.height.max(16),
        shape: if design.round {
            DisplayShape::Circle
        } else {
            DisplayShape::Rect
        },
        format: ImageFormat::Jpeg,
        max_fps: 20,
        max_bytes: None,
        has_brightness: false,
        keepalive_ms: None,
        rotation_offset: 0,
        layers: None,
    };
    let params = CanvasParams::new(design.background_color, design.layers.clone())
        .map(|p| p.with_background(design.background.as_deref()))
        .map_err(|e| ApiError::from(zerorgb_core::Error::from(e)))?;
    let decimals = params.slot_decimals();
    let slots = params
        .sensors()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            GaugeKey::from_reading_decimals(
                Some(sample_reading(s)),
                decimals.get(i).copied().unwrap_or(0),
            )
        })
        .collect();
    let key = CanvasKey::new(slots).with_clock(
        params.needs_minute().then_some(14 * 60 + 35),
        params.needs_second().then_some(42),
        params.needs_date().then_some(20261218),
    );
    let overlays = zerorgb_runtime::html_overlays(&design.layers, |screen, p| {
        super::html_widgets::sample_context(None, screen, p)
    });
    encode(&info, &params, &key, &overlays)
        .map_err(|e| ApiError::from(zerorgb_core::Error::from(e)))
}

fn to_png_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

fn to_jpeg_data_url(jpeg: &[u8]) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    )
}

fn read_summary(dir: &std::path::Path, id: &str) -> Result<SavedCanvasSummary, ApiError> {
    let json_path = dir.join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&json_path)
        .map_err(|e| ApiError::new(ErrorCode::NotFound, e.to_string()))?;
    let design: SavedCanvasDesign = serde_json::from_str(&raw)
        .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
    let png_path = dir.join(format!("{id}.png"));
    let jpg_path = dir.join(format!("{id}.jpg"));
    let thumb = std::fs::read(&png_path)
        .ok()
        .map(|b| to_png_data_url(&b))
        .or_else(|| std::fs::read(&jpg_path).ok().map(|b| to_jpeg_data_url(&b)));
    Ok(SavedCanvasSummary {
        design,
        thumbnail_data_url: thumb,
    })
}

#[tauri::command]
pub async fn list_canvases() -> Result<Vec<SavedCanvasSummary>, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if let Ok(sum) = read_summary(&dir, stem) {
                        out.push(sum);
                    }
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.design.updated_at));
        Ok(out)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn save_canvas(mut design: SavedCanvasDesign) -> Result<SavedCanvasSummary, ApiError> {
    validate_id(&design.id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        let assets_dir = canvases_assets_dir()?.join(&design.id);
        persist_design_assets(&mut design, &assets_dir);
        let png = render_thumbnail_png(&design, None)?;
        let json = serde_json::to_string_pretty(&design)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{}.json", design.id)), json)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{}.png", design.id)), &png)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(SavedCanvasSummary {
            design,
            thumbnail_data_url: Some(to_png_data_url(&png)),
        })
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn rename_canvas(id: String, name: String) -> Result<SavedCanvasSummary, ApiError> {
    validate_id(&id)?;
    let trimmed = name.trim().to_owned();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "canvas name cannot be empty",
        ));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        let mut sum = read_summary(&dir, &id)?;
        sum.design.name = trimmed;
        let json = serde_json::to_string_pretty(&sum.design)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{id}.json")), json)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(sum)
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
    validate_id(&id)?;
    validate_id(&new_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        let orig = read_summary(&dir, &id)?;
        let mut copy = orig.design;
        copy.id = new_id.clone();
        copy.name = new_name;
        copy.updated_at = updated_at;
        let old_assets = canvases_assets_dir()?.join(&id);
        let new_assets = canvases_assets_dir()?.join(&new_id);
        if old_assets.is_dir() {
            let _ = copy_dir_recursive(&old_assets, &new_assets);
            let rewrite = |p: &mut String| {
                let pb = Path::new(p.as_str());
                if let Ok(rel) = pb.strip_prefix(&old_assets) {
                    *p = new_assets.join(rel).to_string_lossy().into_owned();
                }
            };
            if let Some(ref mut bg) = copy.background {
                rewrite(bg);
            }
            for layer in &mut copy.layers {
                if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
                    rewrite(path);
                }
            }
        }
        let json = serde_json::to_string_pretty(&copy)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{new_id}.json")), json)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        let png = render_thumbnail_png(&copy, None)?;
        std::fs::write(dir.join(format!("{new_id}.png")), &png)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(SavedCanvasSummary {
            design: copy,
            thumbnail_data_url: Some(to_png_data_url(&png)),
        })
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

#[tauri::command]
pub async fn delete_canvas(id: String) -> Result<(), ApiError> {
    validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
        let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
        let _ = std::fs::remove_file(dir.join(format!("{id}.jpg")));
        if let Ok(assets_dir) = canvases_assets_dir() {
            let _ = std::fs::remove_dir_all(assets_dir.join(&id));
        }
        Ok(())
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
    validate_id(&id)?;
    let dir = canvases_dir()?;
    let sum = read_summary(&dir, &id)?;
    let design = resolve_saved_design_assets(&sum.design);
    let runtime = state.runtime()?;
    let Response::Devices(devices) = runtime.query(Query::Devices)? else {
        return Err(ApiError::new(ErrorCode::Internal, "unexpected response"));
    };
    let cur_state = devices
        .iter()
        .find(|d| d.info.id.as_str() == device)
        .and_then(|d| d.displays.get(&display))
        .map(|s| s.state.clone())
        .unwrap_or_default();
    runtime.execute(
        Command::SetDisplay {
            device: zerorgb_core::DeviceId(device),
            display,
            state: DisplayState {
                mode: DisplayMode::Canvas {
                    background_color: design.background_color,
                    background: design.background,
                    layers: design.layers,
                },
                brightness: cur_state.brightness,
                rotation: cur_state.rotation,
                hardware_layers: cur_state.hardware_layers,
            },
            ttl_secs: None,
        },
        Origin::Ui,
    )?;
    Ok(())
}

#[tauri::command]
pub async fn preview_widget_sample(
    layer: CanvasLayer,
    width: u32,
    height: u32,
) -> Result<String, ApiError> {
    tauri::async_runtime::spawn_blocking(move || {
        let w = width.max(16);
        let h = height.max(16);
        let design = SavedCanvasDesign {
            id: "sample".into(),
            name: "Sample".into(),
            width: w,
            height: h,
            round: false,
            background_color: Rgb::new(0x0b, 0x0d, 0x12),
            background: None,
            layers: vec![layer],
            updated_at: 0,
        };
        let png = render_design_png(&design, w.max(h))?;
        Ok(to_png_data_url(&png))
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
        let design = SavedCanvasDesign {
            id: "thumb".into(),
            name: "Thumb".into(),
            width: width.max(16),
            height: height.max(16),
            round,
            background_color,
            background,
            layers,
            updated_at: 0,
        };
        let png = render_thumbnail_png(&design, max_edge)?;
        Ok(to_png_data_url(&png))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

fn export_saved_design_to_zip(
    mut design: SavedCanvasDesign,
    zip_path: &Path,
) -> Result<(), ApiError> {
    let mut widgets = Vec::new();
    for layer in &design.layers {
        if let CanvasLayerKind::Html { widget, .. } = &layer.kind {
            if widgets
                .iter()
                .any(|p: &zerorgb_html::WidgetPackage| &p.manifest.id == widget)
            {
                continue;
            }
            widgets.push(super::html_widgets::find_widget(widget)?.0);
        }
    }
    let assets = collect_zip_assets(&mut design);
    let json = serde_json::to_string_pretty(&design)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    zerorgb_html::export_design_bundle_with_assets(&json, &widgets, &assets, zip_path)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
}

/// Exports a saved design as a `.zip` with `design.json`, image assets, and every HTML widget it uses.
#[tauri::command]
pub async fn export_canvas_zip(id: String, zip_path: String) -> Result<(), ApiError> {
    validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        let sum = read_summary(&dir, &id)?;
        export_saved_design_to_zip(sum.design, std::path::Path::new(&zip_path))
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
    validate_id(&design.id)?;
    tauri::async_runtime::spawn_blocking(move || {
        export_saved_design_to_zip(design, std::path::Path::new(&zip_path))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

const BUILT_IN_DESIGNS: &[&str] = &[
    include_str!("../../../../../designs/wide-dashboard/design.json"),
    include_str!("../../../../../designs/square-stats/design.json"),
    include_str!("../../../../../designs/round-ring/design.json"),
    include_str!("../../../../../designs/gauge-ring/design.json"),
    include_str!("../../../../../designs/gauge-minimal/design.json"),
    include_str!("../../../../../designs/panel-dashboard/design.json"),
    include_str!("../../../../../designs/panel-minimal-bar/design.json"),
];

pub(crate) fn built_in_design_packages() -> Vec<zerorgb_store::BuiltInPackage> {
    BUILT_IN_DESIGNS
        .iter()
        .filter_map(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .filter_map(|v| {
            let id = v.get("id")?.as_str()?.to_owned();
            let version = v
                .get("version")
                .and_then(|s| s.as_str())
                .unwrap_or("1.0.0")
                .to_owned();
            Some(zerorgb_store::BuiltInPackage { id, version })
        })
        .collect()
}

/// Exports a template / design package by id as a `.zip` (with `design.json`, image assets,
/// and every HTML widget it uses).
#[tauri::command]
pub async fn export_design_template_zip(id: String, zip_path: String) -> Result<(), ApiError> {
    validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut found = list_design_templates()
            .into_iter()
            .find(|v| v.get("id").and_then(|s| s.as_str()) == Some(id.as_str()))
            .ok_or_else(|| {
                ApiError::new(ErrorCode::NotFound, format!("design '{id}' not found"))
            })?;

        let mut widgets = Vec::new();
        let mut assets: Vec<(String, PathBuf)> = Vec::new();
        let mut mapped: std::collections::HashMap<PathBuf, String> =
            std::collections::HashMap::new();
        let mut used_names: std::collections::HashSet<String> = std::collections::HashSet::new();

        let mut register_asset = |raw: &str| -> Option<String> {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let src = PathBuf::from(trimmed);
            if !src.is_file() {
                return None;
            }
            let canon = std::fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
            if let Some(rel) = mapped.get(&canon) {
                return Some(rel.clone());
            }
            let base = src
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("image.png");
            let mut rel = format!("assets/{base}");
            if used_names.contains(&rel) {
                let p = Path::new(base);
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("png");
                let mut i = 1usize;
                while used_names.contains(&rel) {
                    rel = format!("assets/{stem}_{i}.{ext}");
                    i += 1;
                }
            }
            used_names.insert(rel.clone());
            mapped.insert(canon, rel.clone());
            assets.push((rel.clone(), src));
            Some(rel)
        };

        if let Some(bg) = found
            .get("background")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
        {
            if let Some(rel) = register_asset(&bg) {
                if let Some(obj) = found.as_object_mut() {
                    obj.insert("background".into(), serde_json::Value::String(rel));
                }
            }
        }
        if let Some(raw_widgets) = found.get_mut("widgets").and_then(|v| v.as_array_mut()) {
            for item in raw_widgets {
                if let Some(kind) = item.get_mut("kind").and_then(|v| v.as_object_mut()) {
                    let kind_type = kind.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if kind_type == "html" {
                        if let Some(wid) = kind.get("widget").and_then(|v| v.as_str()) {
                            if !widgets
                                .iter()
                                .any(|p: &zerorgb_html::WidgetPackage| p.manifest.id == wid)
                            {
                                widgets.push(super::html_widgets::find_widget(wid)?.0);
                            }
                        }
                    } else if kind_type == "image" {
                        if let Some(p) =
                            kind.get("path").and_then(|v| v.as_str()).map(str::to_owned)
                        {
                            if let Some(rel) = register_asset(&p) {
                                kind.insert("path".into(), serde_json::Value::String(rel));
                            }
                        }
                    }
                }
            }
        }

        let json = serde_json::to_string_pretty(&found)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        zerorgb_html::export_design_bundle_with_assets(
            &json,
            &widgets,
            &assets,
            std::path::Path::new(&zip_path),
        )
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

fn resolve_design_paths(val: &mut serde_json::Value, dir: &std::path::Path) {
    let resolve_rel = |raw: &str| -> Option<String> {
        let rel = zerorgb_html::validate_relative_path(raw).ok()?;
        let joined = dir.join(rel);
        joined
            .is_file()
            .then(|| joined.to_string_lossy().into_owned())
    };
    if let Some(bg) = val.get("background").and_then(|v| v.as_str()) {
        if let Some(resolved) = resolve_rel(bg) {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("background".into(), serde_json::Value::String(resolved));
            }
        }
    }
    if let Some(widgets) = val.get_mut("widgets").and_then(|v| v.as_array_mut()) {
        for w in widgets {
            if let Some(kind) = w.get_mut("kind").and_then(|v| v.as_object_mut()) {
                let is_image = kind.get("type").and_then(|v| v.as_str()) == Some("image");
                if is_image {
                    if let Some(p) = kind.get("path").and_then(|v| v.as_str()) {
                        if let Some(resolved) = resolve_rel(p) {
                            kind.insert("path".into(), serde_json::Value::String(resolved));
                        }
                    }
                }
            }
        }
    }
}

/// Built-in example designs plus installed/imported designs (`%APPDATA%\zerorgb\designs\*/design.json`).
#[tauri::command]
pub fn list_design_templates() -> Vec<serde_json::Value> {
    let mut list: Vec<serde_json::Value> = Vec::new();
    if let Ok(root) = designs_dir() {
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let dir = entry.path();
                let json_path = dir.join("design.json");
                if !json_path.is_file() {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&json_path) {
                    if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        resolve_design_paths(&mut val, &dir);
                        list.push(val);
                    }
                }
            }
        }
    }
    for s in BUILT_IN_DESIGNS {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(s) {
            let id = val.get("id").and_then(|v| v.as_str());
            if id.is_some_and(|i| {
                !list
                    .iter()
                    .any(|x| x.get("id").and_then(|v| v.as_str()) == Some(i))
            }) {
                list.push(val);
            }
        }
    }
    list
}

/// Import a design `.zip` into `%APPDATA%\zerorgb\designs\<id>` (and any bundled widgets into
/// `%APPDATA%\zerorgb\widgets\<wid>`, never overwriting local widgets).
#[tauri::command]
pub async fn import_design_zip(
    store: State<'_, super::store::StoreState>,
    zip_path: String,
) -> Result<zerorgb_html::ImportedDesign, ApiError> {
    let d_root = designs_dir()?;
    let w_root = super::html_widgets::widgets_dir()?;
    let path = PathBuf::from(zip_path);
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let installed =
            zerorgb_store::InstalledFile::load(&store.config().store_dir().join("installed.json"));
        let res = zerorgb_html::import_design_zip(&path, &d_root, &w_root, |wid| {
            matches!(
                store.widget_status(wid, &installed),
                Some((zerorgb_store::Source::Local, _))
            )
        })
        .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
        let _ = store.mark_design_local(&res.id);
        for wid in &res.imported_widgets {
            let _ = store.mark_widget_local(wid);
        }
        Ok(res)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportedPackageSummary {
    pub kind: String,
    pub id: String,
    pub name: String,
}

/// Auto-detect whether a `.zip` is a widget or design package and import it as `local`.
#[tauri::command]
pub async fn import_package_zip(
    store: State<'_, super::store::StoreState>,
    zip_path: String,
) -> Result<ImportedPackageSummary, ApiError> {
    let d_root = designs_dir()?;
    let w_root = super::html_widgets::widgets_dir()?;
    let path = PathBuf::from(zip_path);
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let kind = zerorgb_html::detect_zip_package_kind(&path)
            .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
        match kind {
            zerorgb_html::ZipPackageKind::Design => {
                let installed = zerorgb_store::InstalledFile::load(
                    &store.config().store_dir().join("installed.json"),
                );
                let res = zerorgb_html::import_design_zip(&path, &d_root, &w_root, |wid| {
                    matches!(
                        store.widget_status(wid, &installed),
                        Some((zerorgb_store::Source::Local, _))
                    )
                })
                .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
                let _ = store.mark_design_local(&res.id);
                for wid in &res.imported_widgets {
                    let _ = store.mark_widget_local(wid);
                }
                Ok(ImportedPackageSummary {
                    kind: "design".into(),
                    id: res.id,
                    name: res.name,
                })
            }
            zerorgb_html::ZipPackageKind::Widget => {
                let m = zerorgb_html::import_widget_zip(&path, &w_root)
                    .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
                let _ = store.mark_widget_local(&m.id);
                Ok(ImportedPackageSummary {
                    kind: "widget".into(),
                    id: m.id,
                    name: m.name,
                })
            }
        }
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[derive(Debug, Clone, Serialize)]
pub struct LocalDesignSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub license: String,
    pub targets: Vec<zerorgb_store::DesignTarget>,
    pub widgets: Vec<zerorgb_store::DesignWidgetDep>,
    pub source: zerorgb_store::Source,
    pub thumbnail_data_url: Option<String>,
}

fn render_design_package_thumbnail(val: &serde_json::Value) -> Option<String> {
    let targets = val.get("targets").and_then(|v| v.as_array());
    let (w, h, round) = targets
        .and_then(|arr| arr.first())
        .map_or((320, 320, false), |t| {
            if let (Some(w), Some(h)) = (
                t.get("width").and_then(serde_json::Value::as_u64),
                t.get("height").and_then(serde_json::Value::as_u64),
            ) {
                (w as u32, h as u32, false)
            } else {
                match t.get("aspect").and_then(|v| v.as_str()) {
                    Some("wide") => (1920, 480, false),
                    Some("round") => (400, 400, true),
                    Some("portrait") => (320, 480, false),
                    _ => (320, 320, false),
                }
            }
        });
    let bg_color: Rgb = val
        .get("background_color")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let background = val
        .get("background")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let raw_widgets = val.get("widgets").and_then(|v| v.as_array())?;
    let mut layers = Vec::with_capacity(raw_widgets.len());
    for (idx, item) in raw_widgets.iter().enumerate() {
        let kind: CanvasLayerKind = serde_json::from_value(item.get("kind")?.clone()).ok()?;
        let x = item
            .get("x")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32
            * w as f32;
        let y = item
            .get("y")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32
            * h as f32;
        let lw = (item
            .get("w")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0) as f32
            * w as f32)
            .max(12.0);
        let lh = (item
            .get("h")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0) as f32
            * h as f32)
            .max(12.0);
        layers.push(CanvasLayer {
            id: format!("p{idx}"),
            kind,
            x,
            y,
            w: lw,
            h: lh,
            rotation: item
                .get("rotation")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0) as f32,
            opacity: item
                .get("opacity")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0) as f32,
            visible: item
                .get("visible")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            locked: item
                .get("locked")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        });
    }
    let design = SavedCanvasDesign {
        id: "preview".into(),
        name: "Preview".into(),
        width: w,
        height: h,
        round,
        background_color: bg_color,
        background,
        layers,
        updated_at: 0,
    };
    render_thumbnail_png(&design, None)
        .ok()
        .map(|b| to_png_data_url(&b))
}

#[tauri::command]
pub async fn list_local_designs(
    store: State<'_, super::store::StoreState>,
) -> Result<Vec<LocalDesignSummary>, ApiError> {
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let installed =
            zerorgb_store::InstalledFile::load(&store.config().store_dir().join("installed.json"));
        let mut out = Vec::new();
        for mut val in list_design_templates() {
            let Some(id) = val.get("id").and_then(|v| v.as_str()).map(str::to_owned) else {
                continue;
            };
            let source = store
                .design_status(&id, &installed)
                .map_or(zerorgb_store::Source::Bundled, |(s, _)| s);
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_owned();
            let version = val
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("1.0.0")
                .to_owned();
            let author = val
                .get("author")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let license = val
                .get("license")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let targets: Vec<zerorgb_store::DesignTarget> = val
                .get("targets")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let widgets = serde_json::to_vec(&val)
                .ok()
                .and_then(|b| zerorgb_store::DesignManifestLite::parse(&b).ok())
                .map(|m| m.widget_deps())
                .unwrap_or_default();
            // Prefer disk preview.png if present, else render thumbnail.
            let disk_preview = designs_dir()
                .ok()
                .map(|d| d.join(&id).join("preview.png"))
                .filter(|p| p.is_file())
                .and_then(|p| std::fs::read(p).ok())
                .map(|b| {
                    format!(
                        "data:image/png;base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(b)
                    )
                });
            if let Ok(d) = designs_dir() {
                let dir = d.join(&id);
                if dir.is_dir() {
                    resolve_design_paths(&mut val, &dir);
                }
            }
            let thumbnail_data_url = disk_preview.or_else(|| render_design_package_thumbnail(&val));
            out.push(LocalDesignSummary {
                id,
                name,
                version,
                author,
                license,
                targets,
                widgets,
                source,
                thumbnail_data_url,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders the designs listed in `DUMP_IN` (a JSON array of `SavedCanvasDesign`) with the real
    /// thumbnail path and writes `<index>.jpg` into `DUMP_OUT`. Used to produce trustworthy
    /// screenshots of the editor with a stubbed backend.
    #[test]
    #[ignore = "writes JPEGs; set DUMP_IN and DUMP_OUT"]
    fn dump_design_renders() {
        let input = std::env::var("DUMP_IN").expect("DUMP_IN");
        let out = PathBuf::from(std::env::var("DUMP_OUT").expect("DUMP_OUT"));
        std::fs::create_dir_all(&out).unwrap();
        let designs: Vec<SavedCanvasDesign> =
            serde_json::from_str(&std::fs::read_to_string(input).unwrap()).unwrap();
        for (i, d) in designs.iter().enumerate() {
            let edge = d.width.max(d.height).min(1920);
            if std::env::var("DUMP_FMT").as_deref() == Ok("png") {
                let png = render_design_png(d, edge).unwrap();
                std::fs::write(out.join(format!("{i}.png")), png).unwrap();
            } else {
                let jpeg = render_design_jpeg(d, edge).unwrap();
                std::fs::write(out.join(format!("{i}.jpg")), jpeg).unwrap();
            }
        }
    }

    #[test]
    fn image_widget_persists_exports_and_resolves_paths() {
        use zerorgb_core::display::FitMode;
        use zerorgb_html::{encode_rgba_jpeg, RgbaImage};

        let dir = std::env::temp_dir().join(format!("zerorgb-img-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src_dir = dir.join("src");
        let assets_dir = dir.join("canvases_assets");
        let designs_dir = dir.join("designs");
        let widgets_dir = dir.join("widgets");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_img = src_dir.join("avatar.jpg");
        let img = RgbaImage::from_fn(24, 24, |_, _| {
            *zerorgb_html::RgbaImage::new(1, 1).get_pixel(0, 0)
        });
        drop(img);
        let mut raw = RgbaImage::new(24, 24);
        for p in raw.pixels_mut() {
            *p = [255, 64, 32, 255].into();
        }
        let jpg_bytes = encode_rgba_jpeg(&raw, 90).unwrap();
        std::fs::write(&src_img, jpg_bytes).unwrap();

        let mut design = SavedCanvasDesign {
            id: "d_img_test".into(),
            name: "Img Test".into(),
            width: 120,
            height: 120,
            round: false,
            background_color: Rgb::BLACK,
            background: None,
            layers: vec![CanvasLayer {
                id: "l1".into(),
                kind: CanvasLayerKind::Image {
                    path: src_img.to_string_lossy().into_owned(),
                    fit: FitMode::Stretch,
                },
                x: 20.0,
                y: 20.0,
                w: 80.0,
                h: 80.0,
                rotation: 0.0,
                opacity: 1.0,
                visible: true,
                locked: false,
            }],
            updated_at: 1,
        };

        // Saving persists asset into canvases assets folder.
        persist_design_assets(&mut design, &assets_dir);
        let CanvasLayerKind::Image {
            path: saved_path, ..
        } = &design.layers[0].kind
        else {
            panic!("expected image layer");
        };
        assert!(saved_path.starts_with(&*assets_dir.to_string_lossy()));
        assert!(std::path::Path::new(saved_path).is_file());

        // Removing original file still renders thumbnail from persisted asset.
        std::fs::remove_file(&src_img).unwrap();
        let thumb = render_thumbnail_png(&design, None).unwrap();
        assert!(thumb.starts_with(b"\x89PNG"));
        let _ = render_design_jpeg(&design, 120).unwrap();

        // Exporting collects assets into zip and rewrites paths to assets/<file>.
        let zip_path = dir.join("export.zip");
        let mut export_design = design.clone();
        let assets = collect_zip_assets(&mut export_design);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].0, "assets/avatar.jpg");
        let json = serde_json::to_string_pretty(&export_design).unwrap();
        zerorgb_html::export_design_bundle_with_assets(&json, &[], &assets, &zip_path).unwrap();

        // Importing extracts assets and resolve_design_paths yields full path.
        let imported =
            zerorgb_html::import_design_zip(&zip_path, &designs_dir, &widgets_dir, |_| false)
                .unwrap();
        let dest_dir = designs_dir.join(&imported.id);
        let mut val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dest_dir.join("design.json")).unwrap())
                .unwrap();
        resolve_design_paths(&mut val, &dest_dir);
        let resolved = val["widgets"][0]["kind"]["path"].as_str().unwrap();
        assert!(std::path::Path::new(resolved).is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn picked_asset_copies_into_canvases_assets_without_source_path() {
        use zerorgb_html::{encode_rgba_jpeg, RgbaImage};

        let dir = std::env::temp_dir().join(format!("zerorgb-picked-asset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src_dir = dir.join("scratch");
        let canvases_root = dir.join("canvases");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_img = src_dir.join("emblem.png");
        let raw = RgbaImage::new(16, 16);
        let bytes = zerorgb_html::encode_rgba_png(&raw).unwrap();
        std::fs::write(&src_img, bytes).unwrap();
        let _ = encode_rgba_jpeg;

        let rel = import_canvas_asset_into(&src_img.to_string_lossy(), &canvases_root).unwrap();
        assert!(rel.starts_with("assets/picked/"));
        assert!(rel.ends_with("/emblem.png"));
        assert!(!rel.contains("scratch"));

        let resolved = resolve_canvas_asset_path_in(&rel, &canvases_root).unwrap();
        assert!(resolved.is_file());
        // Path traversal rejected
        assert!(resolve_canvas_asset_path_in("assets/../secret.png", &canvases_root).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
