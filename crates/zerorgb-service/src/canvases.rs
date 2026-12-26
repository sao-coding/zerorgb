//! GUI-free persistence, template management, zip import/export, and thumbnail rendering for
//! custom LCD canvas designs (`AppPaths::canvases_dir` and `AppPaths::designs_dir`).

use crate::{assets, html_widgets};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::display::{
    CanvasLayer, CanvasLayerKind, DisplayInfo, DisplayMode, DisplayShape, DisplayState, ImageFormat,
};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::{AppPaths, Rgb};
use zerorgb_display::{preview_canvas_png, CanvasKey, CanvasParams, GaugeKey};
use zerorgb_runtime::sensors::SensorHub;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedPackageSummary {
    pub kind: String,
    pub id: String,
    pub name: String,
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

#[derive(Debug, Clone)]
pub struct PreviewThumbnailRequest {
    pub width: u32,
    pub height: u32,
    pub round: bool,
    pub background_color: Rgb,
    pub background: Option<String>,
    pub layers: Vec<CanvasLayer>,
    pub max_edge: Option<u32>,
}

pub fn validate_id(id: &str) -> Result<(), ApiError> {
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

fn resolve_saved_design_assets(paths: &AppPaths, design: &SavedCanvasDesign) -> SavedCanvasDesign {
    let mut resolved = design.clone();
    if let Some(bg) = resolved.background.as_mut() {
        if let Some(p) = assets::resolve_managed_asset_path(paths, bg) {
            *bg = p.to_string_lossy().into_owned();
        }
    }
    for layer in &mut resolved.layers {
        if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
            if let Some(p) = assets::resolve_managed_asset_path(paths, path) {
                *path = p.to_string_lossy().into_owned();
            }
        }
    }
    resolved
}

fn copy_asset_into(
    paths: &AppPaths,
    src_raw: &str,
    assets_dir: &Path,
    copied: &mut HashMap<PathBuf, String>,
) -> Option<String> {
    let trimmed = src_raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let src = assets::resolve_asset_str(paths, trimmed);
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

fn persist_design_assets(paths: &AppPaths, design: &mut SavedCanvasDesign, assets_dir: &Path) {
    let mut copied = HashMap::new();
    if let Some(bg) = design.background.as_deref() {
        if let Some(persisted) = copy_asset_into(paths, bg, assets_dir, &mut copied) {
            design.background = Some(persisted);
        }
    }
    for layer in &mut design.layers {
        if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
            if let Some(persisted) = copy_asset_into(paths, path, assets_dir, &mut copied) {
                *path = persisted;
            }
        }
    }
}

fn collect_zip_assets(paths: &AppPaths, design: &mut SavedCanvasDesign) -> Vec<(String, PathBuf)> {
    let mut collected: Vec<(String, PathBuf)> = Vec::new();
    let mut mapped: HashMap<PathBuf, String> = HashMap::new();
    let mut used_names: HashSet<String> = HashSet::new();

    let mut register = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let src = assets::resolve_asset_str(paths, trimmed);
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
        let sanitized = assets::sanitize_asset_filename(base);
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
        collected.push((rel.clone(), src));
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
    collected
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
    paths: &AppPaths,
    sensors: Option<&SensorHub>,
    design: &SavedCanvasDesign,
    max_edge: Option<u32>,
) -> Result<Vec<u8>, ApiError> {
    render_design_png(paths, sensors, design, max_edge.unwrap_or(THUMB_MAX_EDGE))
}

pub fn render_design_png(
    paths: &AppPaths,
    sensors: Option<&SensorHub>,
    design: &SavedCanvasDesign,
    max_edge: u32,
) -> Result<Vec<u8>, ApiError> {
    render_design_with(paths, sensors, design, |info, params, key, overlays| {
        preview_canvas_png(info, params, 0, key, Some(max_edge), overlays, None)
    })
}

#[cfg(test)]
fn render_design_jpeg(
    paths: &AppPaths,
    sensors: Option<&SensorHub>,
    design: &SavedCanvasDesign,
    max_edge: u32,
) -> Result<Vec<u8>, ApiError> {
    render_design_with(paths, sensors, design, |info, params, key, overlays| {
        zerorgb_display::preview_canvas_jpeg(info, params, 0, key, max_edge, overlays)
    })
}

fn render_design_with(
    paths: &AppPaths,
    sensors: Option<&SensorHub>,
    design: &SavedCanvasDesign,
    encode: impl FnOnce(
        &DisplayInfo,
        &CanvasParams,
        &CanvasKey,
        &[(usize, zerorgb_html::RgbaImage)],
    ) -> zerorgb_display::Result<Vec<u8>>,
) -> Result<Vec<u8>, ApiError> {
    let design = &resolve_saved_design_assets(paths, design);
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
    let overlays =
        zerorgb_runtime::html_overlays_in(Some(&paths.widgets_dir), &design.layers, |screen, p| {
            html_widgets::sample_context(sensors, screen, p)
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

fn read_summary(dir: &Path, id: &str) -> Result<SavedCanvasSummary, ApiError> {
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

pub fn list_canvases(paths: &AppPaths) -> Result<Vec<SavedCanvasSummary>, ApiError> {
    let dir = &paths.canvases_dir;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let entries =
        std::fs::read_dir(dir).map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if let Ok(sum) = read_summary(dir, stem) {
                    out.push(sum);
                }
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.design.updated_at));
    Ok(out)
}

pub fn save_canvas(
    paths: &AppPaths,
    mut design: SavedCanvasDesign,
) -> Result<SavedCanvasSummary, ApiError> {
    validate_id(&design.id)?;
    let dir = &paths.canvases_dir;
    std::fs::create_dir_all(dir).map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    let assets_dir = dir.join("assets").join(&design.id);
    persist_design_assets(paths, &mut design, &assets_dir);
    let png = render_thumbnail_png(paths, None, &design, None)?;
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
}

pub fn rename_canvas(
    paths: &AppPaths,
    id: &str,
    name: &str,
) -> Result<SavedCanvasSummary, ApiError> {
    validate_id(id)?;
    let trimmed = name.trim().to_owned();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "canvas name cannot be empty",
        ));
    }
    let dir = &paths.canvases_dir;
    let mut sum = read_summary(dir, id)?;
    sum.design.name = trimmed;
    let json = serde_json::to_string_pretty(&sum.design)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    std::fs::write(dir.join(format!("{id}.json")), json)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    Ok(sum)
}

pub fn duplicate_canvas(
    paths: &AppPaths,
    id: &str,
    new_id: &str,
    new_name: String,
    updated_at: u64,
) -> Result<SavedCanvasSummary, ApiError> {
    validate_id(id)?;
    validate_id(new_id)?;
    let dir = &paths.canvases_dir;
    let orig = read_summary(dir, id)?;
    let mut copy = orig.design;
    copy.id = new_id.to_owned();
    copy.name = new_name;
    copy.updated_at = updated_at;

    let canvases_assets = dir.join("assets");
    let old_assets = canvases_assets.join(id);
    let new_assets = canvases_assets.join(new_id);
    if old_assets.is_dir() {
        let _ = copy_dir_recursive(&old_assets, &new_assets);
        let old_rel_prefix = format!("assets/{id}/");
        let new_rel_prefix = format!("assets/{new_id}/");
        let rewrite = |p: &mut String| {
            let pb = Path::new(p.as_str());
            if let Ok(rel) = pb.strip_prefix(&old_assets) {
                *p = new_assets.join(rel).to_string_lossy().into_owned();
                return;
            }
            let normalized = p.replace('\\', "/");
            if let Some(rest) = normalized.strip_prefix(&old_rel_prefix) {
                *p = format!("{new_rel_prefix}{rest}");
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
    let png = render_thumbnail_png(paths, None, &copy, None)?;
    std::fs::write(dir.join(format!("{new_id}.png")), &png)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    Ok(SavedCanvasSummary {
        design: copy,
        thumbnail_data_url: Some(to_png_data_url(&png)),
    })
}

pub fn delete_canvas(paths: &AppPaths, id: &str) -> Result<(), ApiError> {
    validate_id(id)?;
    let dir = &paths.canvases_dir;
    let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.jpg")));
    let _ = std::fs::remove_dir_all(dir.join("assets").join(id));
    Ok(())
}

pub fn apply_canvas_to_screen(
    paths: &AppPaths,
    control: &dyn ControlPlane,
    device: String,
    display: String,
    id: &str,
) -> Result<(), ApiError> {
    validate_id(id)?;
    let sum = read_summary(&paths.canvases_dir, id)?;
    let design = resolve_saved_design_assets(paths, &sum.design);
    let Response::Devices(devices) = control.query(Query::Devices)? else {
        return Err(ApiError::new(ErrorCode::Internal, "unexpected response"));
    };
    let cur_state = devices
        .iter()
        .find(|d| d.info.id.as_str() == device)
        .and_then(|d| d.displays.get(&display))
        .map(|s| s.state.clone())
        .unwrap_or_default();
    control.execute(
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

pub fn preview_widget_sample(
    paths: &AppPaths,
    layer: CanvasLayer,
    width: u32,
    height: u32,
) -> Result<String, ApiError> {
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
    let png = render_design_png(paths, None, &design, w.max(h))?;
    Ok(to_png_data_url(&png))
}

/// Renders a crisp PNG thumbnail of any design/template at `max_edge` (capped at native resolution).
pub fn preview_design_thumbnail(
    paths: &AppPaths,
    req: PreviewThumbnailRequest,
) -> Result<String, ApiError> {
    let design = SavedCanvasDesign {
        id: "thumb".into(),
        name: "Thumb".into(),
        width: req.width.max(16),
        height: req.height.max(16),
        round: req.round,
        background_color: req.background_color,
        background: req.background,
        layers: req.layers,
        updated_at: 0,
    };
    let png = render_thumbnail_png(paths, None, &design, req.max_edge)?;
    Ok(to_png_data_url(&png))
}

fn export_saved_design_to_zip_bytes(
    paths: &AppPaths,
    mut design: SavedCanvasDesign,
) -> Result<Vec<u8>, ApiError> {
    let mut widgets = Vec::new();
    for layer in &design.layers {
        if let CanvasLayerKind::Html { widget, .. } = &layer.kind {
            if widgets
                .iter()
                .any(|p: &zerorgb_html::WidgetPackage| &p.manifest.id == widget)
            {
                continue;
            }
            widgets.push(html_widgets::find_widget(paths, widget)?.0);
        }
    }
    let collected = collect_zip_assets(paths, &mut design);
    let json = serde_json::to_string_pretty(&design)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    zerorgb_html::export_design_bundle_with_assets_bytes(&json, &widgets, &collected)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
}

/// Exports a saved design as `.zip` bytes with `design.json`, image assets, and HTML widgets.
pub fn export_canvas_zip_bytes(paths: &AppPaths, id: &str) -> Result<Vec<u8>, ApiError> {
    validate_id(id)?;
    let sum = read_summary(&paths.canvases_dir, id)?;
    export_saved_design_to_zip_bytes(paths, sum.design)
}

/// Exports an arbitrary design (such as an instantiated template) as `.zip` bytes.
pub fn export_canvas_data_zip_bytes(
    paths: &AppPaths,
    design: SavedCanvasDesign,
) -> Result<Vec<u8>, ApiError> {
    validate_id(&design.id)?;
    export_saved_design_to_zip_bytes(paths, design)
}

const BUILT_IN_DESIGNS: &[&str] = &[
    include_str!("../../../designs/wide-dashboard/design.json"),
    include_str!("../../../designs/square-stats/design.json"),
    include_str!("../../../designs/round-ring/design.json"),
    include_str!("../../../designs/gauge-ring/design.json"),
    include_str!("../../../designs/gauge-minimal/design.json"),
    include_str!("../../../designs/panel-dashboard/design.json"),
    include_str!("../../../designs/panel-minimal-bar/design.json"),
];

pub fn built_in_design_packages() -> Vec<zerorgb_store::BuiltInPackage> {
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

/// Exports a template / design package by id as `.zip` bytes (with `design.json`, image assets,
/// and every HTML widget it uses).
pub fn export_design_template_zip_bytes(paths: &AppPaths, id: &str) -> Result<Vec<u8>, ApiError> {
    validate_id(id)?;
    let mut found = list_design_templates(paths)
        .into_iter()
        .find(|v| v.get("id").and_then(|s| s.as_str()) == Some(id))
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, format!("design '{id}' not found")))?;

    let mut widgets = Vec::new();
    let mut collected: Vec<(String, PathBuf)> = Vec::new();
    let mut mapped: HashMap<PathBuf, String> = HashMap::new();
    let mut used_names: HashSet<String> = HashSet::new();

    let mut register_asset = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let src = assets::resolve_asset_str(paths, trimmed);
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
        let sanitized = assets::sanitize_asset_filename(base);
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
        collected.push((rel.clone(), src));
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
                            widgets.push(html_widgets::find_widget(paths, wid)?.0);
                        }
                    }
                } else if kind_type == "image" {
                    if let Some(p) = kind.get("path").and_then(|v| v.as_str()).map(str::to_owned) {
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
    zerorgb_html::export_design_bundle_with_assets_bytes(&json, &widgets, &collected)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
}

/// Rewrite bundle-relative asset references (`assets/...`) inside an installed design JSON to
/// managed references (`designs/<id>/assets/...`) so no absolute host path is ever leaked.
fn resolve_design_refs(val: &mut serde_json::Value, dir: &Path, design_id: &str) {
    let resolve_rel = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        let rel = zerorgb_html::validate_relative_path(trimmed).ok()?;
        let mut comps = rel.components();
        if !matches!(comps.next(), Some(Component::Normal(c)) if c == "assets") {
            return None;
        }
        let joined = dir.join(&rel);
        if !joined.is_file() {
            return None;
        }
        let posix = rel.to_string_lossy().replace('\\', "/");
        Some(format!("designs/{design_id}/{posix}"))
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
                if kind.get("type").and_then(|v| v.as_str()) == Some("image") {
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

/// Built-in example designs plus installed/imported designs (`designs/*/design.json`).
pub fn list_design_templates(paths: &AppPaths) -> Vec<serde_json::Value> {
    let mut list: Vec<serde_json::Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&paths.designs_dir) {
        for entry in entries.flatten() {
            let dir = entry.path();
            let json_path = dir.join("design.json");
            if !json_path.is_file() {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&json_path) {
                if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let dir_id = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    let design_id = val
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(dir_id)
                        .to_owned();
                    resolve_design_refs(&mut val, &dir, &design_id);
                    list.push(val);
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

fn validate_staged_design_zip(
    paths: &AppPaths,
    zip_bytes: &[u8],
    skip_local: &impl Fn(&str) -> bool,
) -> Result<(), ApiError> {
    let stage =
        tempfile::tempdir().map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    let stage_designs = stage.path().join("designs");
    let stage_widgets = stage.path().join("widgets");
    let preview = zerorgb_html::import_design_zip_bytes(
        zip_bytes,
        &stage_designs,
        &stage_widgets,
        skip_local,
    )
    .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
    let json_path = stage_designs.join(&preview.id).join("design.json");
    let raw = std::fs::read_to_string(&json_path)
        .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
    assets::validate_design_json_refs(paths, &val, true)
}

/// Import a design `.zip` from bytes into `paths.designs_dir/<id>` (and bundled widgets into
/// `paths.widgets_dir/<wid>`, never overwriting local widgets).
pub fn import_design_zip_bytes(
    paths: &AppPaths,
    store: &zerorgb_store::Store,
    zip_bytes: &[u8],
) -> Result<zerorgb_html::ImportedDesign, ApiError> {
    let installed =
        zerorgb_store::InstalledFile::load(&store.config().store_dir().join("installed.json"));
    let skip_local = |wid: &str| {
        matches!(
            store.widget_status(wid, &installed),
            Some((zerorgb_store::Source::Local, _))
        )
    };
    validate_staged_design_zip(paths, zip_bytes, &skip_local)?;
    let res = zerorgb_html::import_design_zip_bytes(
        zip_bytes,
        &paths.designs_dir,
        &paths.widgets_dir,
        skip_local,
    )
    .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
    let _ = store.mark_design_local(&res.id);
    for wid in &res.imported_widgets {
        let _ = store.mark_widget_local(wid);
    }
    Ok(res)
}

/// Auto-detect whether `.zip` bytes are a widget or design package and import as `local`.
pub fn import_package_zip_bytes(
    paths: &AppPaths,
    store: &zerorgb_store::Store,
    zip_bytes: &[u8],
) -> Result<ImportedPackageSummary, ApiError> {
    let kind = zerorgb_html::detect_zip_package_kind_bytes(zip_bytes)
        .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
    match kind {
        zerorgb_html::ZipPackageKind::Design => {
            let res = import_design_zip_bytes(paths, store, zip_bytes)?;
            Ok(ImportedPackageSummary {
                kind: "design".into(),
                id: res.id,
                name: res.name,
            })
        }
        zerorgb_html::ZipPackageKind::Widget => {
            let m = html_widgets::import_html_widget_bytes(paths, store, zip_bytes)?;
            Ok(ImportedPackageSummary {
                kind: "widget".into(),
                id: m.id,
                name: m.name,
            })
        }
    }
}

fn render_design_package_thumbnail(paths: &AppPaths, val: &serde_json::Value) -> Option<String> {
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
    render_thumbnail_png(paths, None, &design, None)
        .ok()
        .map(|b| to_png_data_url(&b))
}

pub fn list_local_designs(
    paths: &AppPaths,
    store: &zerorgb_store::Store,
) -> Result<Vec<LocalDesignSummary>, ApiError> {
    let installed =
        zerorgb_store::InstalledFile::load(&store.config().store_dir().join("installed.json"));
    let mut out = Vec::new();
    for mut val in list_design_templates(paths) {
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
        let design_dir = paths.designs_dir.join(&id);
        let disk_preview = Some(design_dir.join("preview.png"))
            .filter(|p| p.is_file())
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| to_png_data_url(&b));
        if design_dir.is_dir() {
            resolve_design_refs(&mut val, &design_dir, &id);
        }
        let thumbnail_data_url =
            disk_preview.or_else(|| render_design_package_thumbnail(paths, &val));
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerorgb_core::display::FitMode;
    use zerorgb_html::{encode_rgba_jpeg, encode_rgba_png, RgbaImage};
    use zerorgb_store::{Store, StoreConfig};

    fn test_paths(root: &Path) -> AppPaths {
        AppPaths::with_config_dir(root.join("config"))
    }

    fn make_png(rgba: [u8; 4]) -> Vec<u8> {
        let mut img = RgbaImage::new(16, 16);
        for p in img.pixels_mut() {
            *p = rgba.into();
        }
        encode_rgba_png(&img).unwrap()
    }

    /// Renders the designs listed in `DUMP_IN` (a JSON array of `SavedCanvasDesign`) with the real
    /// thumbnail path and writes `<index>.jpg` into `DUMP_OUT`.
    #[test]
    #[ignore = "writes JPEGs; set DUMP_IN and DUMP_OUT"]
    fn dump_design_renders() {
        let paths = AppPaths::default_for_user();
        let input = std::env::var("DUMP_IN").expect("DUMP_IN");
        let out = PathBuf::from(std::env::var("DUMP_OUT").expect("DUMP_OUT"));
        std::fs::create_dir_all(&out).unwrap();
        let designs: Vec<SavedCanvasDesign> =
            serde_json::from_str(&std::fs::read_to_string(input).unwrap()).unwrap();
        for (i, d) in designs.iter().enumerate() {
            let edge = d.width.max(d.height).min(1920);
            if std::env::var("DUMP_FMT").as_deref() == Ok("png") {
                let png = render_design_png(&paths, None, d, edge).unwrap();
                std::fs::write(out.join(format!("{i}.png")), png).unwrap();
            } else {
                let jpeg = render_design_jpeg(&paths, None, d, edge).unwrap();
                std::fs::write(out.join(format!("{i}.jpg")), jpeg).unwrap();
            }
        }
    }

    #[test]
    fn image_widget_persists_exports_and_resolves_paths() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let src_dir = dir.path().join("src");
        let assets_dir = paths.canvases_dir.join("assets").join("d_img_test");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_img = src_dir.join("avatar.jpg");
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
        persist_design_assets(&paths, &mut design, &assets_dir);
        let CanvasLayerKind::Image {
            path: saved_path, ..
        } = &design.layers[0].kind
        else {
            panic!("expected image layer");
        };
        assert!(saved_path.starts_with(&*assets_dir.to_string_lossy()));
        assert!(Path::new(saved_path).is_file());

        // Removing original file still renders thumbnail from persisted asset.
        std::fs::remove_file(&src_img).unwrap();
        let thumb = render_thumbnail_png(&paths, None, &design, None).unwrap();
        assert!(thumb.starts_with(b"\x89PNG"));
        let _ = render_design_jpeg(&paths, None, &design, 120).unwrap();

        // Exporting collects assets into zip bytes and rewrites paths to assets/<file>.
        let mut export_design = design.clone();
        let zip_assets = collect_zip_assets(&paths, &mut export_design);
        assert_eq!(zip_assets.len(), 1);
        assert_eq!(zip_assets[0].0, "assets/avatar.jpg");
        let json = serde_json::to_string_pretty(&export_design).unwrap();
        let zip_bytes =
            zerorgb_html::export_design_bundle_with_assets_bytes(&json, &[], &zip_assets).unwrap();

        // Importing extracts assets and resolve_design_refs yields managed path without leaking host paths.
        let imported = zerorgb_html::import_design_zip_bytes(
            &zip_bytes,
            &paths.designs_dir,
            &paths.widgets_dir,
            |_| false,
        )
        .unwrap();
        let dest_dir = paths.designs_dir.join(&imported.id);
        let mut val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dest_dir.join("design.json")).unwrap())
                .unwrap();
        resolve_design_refs(&mut val, &dest_dir, &imported.id);
        let resolved_ref = val["widgets"][0]["kind"]["path"].as_str().unwrap();
        assert_eq!(
            resolved_ref,
            format!("designs/{}/assets/avatar.jpg", imported.id)
        );
        let resolved_disk = assets::resolve_design_asset_path_in(resolved_ref, &paths.designs_dir)
            .expect("managed design asset path resolves");
        assert!(resolved_disk.is_file());
    }

    #[test]
    fn canvas_crud_export_and_template_refs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let picked =
            assets::import_canvas_asset_bytes(&paths, "bg.png", &make_png([10, 20, 30, 255]))
                .unwrap();

        let design = SavedCanvasDesign {
            id: "canvas_one".into(),
            name: "First".into(),
            width: 128,
            height: 128,
            round: false,
            background_color: Rgb::BLACK,
            background: Some(picked.asset_ref),
            layers: Vec::new(),
            updated_at: 100,
        };
        let saved = save_canvas(&paths, design).unwrap();
        assert!(saved.thumbnail_data_url.is_some());
        assert_eq!(list_canvases(&paths).unwrap().len(), 1);

        let renamed = rename_canvas(&paths, "canvas_one", "  Renamed  ").unwrap();
        assert_eq!(renamed.design.name, "Renamed");

        let dup = duplicate_canvas(&paths, "canvas_one", "canvas_two", "Copy".into(), 200).unwrap();
        assert_eq!(dup.design.id, "canvas_two");
        assert_eq!(list_canvases(&paths).unwrap()[0].design.id, "canvas_two");

        // Export saved canvas and import via Store -> list_design_templates hides host path.
        let zip_bytes = export_canvas_zip_bytes(&paths, "canvas_one").unwrap();
        let store = Store::new(StoreConfig::from_paths(&paths, "0.3.2", "1"));
        let imported = import_package_zip_bytes(&paths, &store, &zip_bytes).unwrap();
        assert_eq!(imported.kind, "design");

        let templates = list_design_templates(&paths);
        let tpl = templates
            .iter()
            .find(|v| v.get("id").and_then(|s| s.as_str()) == Some(imported.id.as_str()))
            .expect("imported template listed");
        let bg_ref = tpl.get("background").and_then(|v| v.as_str()).unwrap();
        assert!(bg_ref.starts_with(&format!("designs/{}/assets/", imported.id)));
        assert!(!bg_ref.contains(&*dir.path().to_string_lossy()));

        // Re-exporting the template resolves its relative `designs/<id>/assets/...` ref cleanly.
        let reexported = export_design_template_zip_bytes(&paths, &imported.id).unwrap();
        assert!(reexported.starts_with(b"PK\x03\x04"));

        delete_canvas(&paths, "canvas_one").unwrap();
        delete_canvas(&paths, "canvas_two").unwrap();
        assert_eq!(list_canvases(&paths).unwrap().len(), 0);
    }

    #[test]
    fn import_design_zip_rejects_unsafe_asset_refs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let store = Store::new(StoreConfig::from_paths(&paths, "0.3.2", "1"));
        let evil_json = serde_json::json!({
            "id": "evil-design",
            "name": "Evil",
            "version": "1.0.0",
            "targets": [{ "width": 120, "height": 120 }],
            "background": "/etc/passwd",
            "widgets": []
        });
        let zip_bytes =
            zerorgb_html::export_design_bundle_bytes(&evil_json.to_string(), &[]).unwrap();
        let err = import_design_zip_bytes(&paths, &store, &zip_bytes).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(!paths.designs_dir.join("evil-design").exists());
    }
}
