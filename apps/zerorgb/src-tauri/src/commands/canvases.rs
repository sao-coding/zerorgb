//! Persistence and thumbnail rendering for saved custom LCD canvas designs (`%APPDATA%\zerorgb\canvases`).

use crate::{system, AppState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::State;
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::display::{
    CanvasLayer, CanvasLayerKind, DisplayInfo, DisplayMode, DisplayShape, DisplayState, ImageFormat,
};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;
use zerorgb_display::{preview_canvas_jpeg, CanvasKey, CanvasParams, GaugeKey};

const THUMB_MAX_EDGE: u32 = 360;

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

fn render_thumbnail_jpeg(design: &SavedCanvasDesign) -> Result<Vec<u8>, ApiError> {
    render_design_jpeg(design, THUMB_MAX_EDGE)
}

fn render_design_jpeg(design: &SavedCanvasDesign, max_edge: u32) -> Result<Vec<u8>, ApiError> {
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
    preview_canvas_jpeg(&info, &params, 0, &key, max_edge, &overlays)
        .map_err(|e| ApiError::from(zerorgb_core::Error::from(e)))
}

fn to_data_url(jpeg: &[u8]) -> String {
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
    let jpg_path = dir.join(format!("{id}.jpg"));
    let thumb = std::fs::read(&jpg_path).ok().map(|b| to_data_url(&b));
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
pub async fn save_canvas(design: SavedCanvasDesign) -> Result<SavedCanvasSummary, ApiError> {
    validate_id(&design.id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        let jpeg = render_thumbnail_jpeg(&design)?;
        let json = serde_json::to_string_pretty(&design)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{}.json", design.id)), json)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{}.jpg", design.id)), &jpeg)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(SavedCanvasSummary {
            design,
            thumbnail_data_url: Some(to_data_url(&jpeg)),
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
        let json = serde_json::to_string_pretty(&copy)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        std::fs::write(dir.join(format!("{new_id}.json")), json)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        let jpeg = render_thumbnail_jpeg(&copy)?;
        std::fs::write(dir.join(format!("{new_id}.jpg")), &jpeg)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        Ok(SavedCanvasSummary {
            design: copy,
            thumbnail_data_url: Some(to_data_url(&jpeg)),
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
        let _ = std::fs::remove_file(dir.join(format!("{id}.jpg")));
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
                    background_color: sum.design.background_color,
                    background: sum.design.background,
                    layers: sum.design.layers,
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
        let design = SavedCanvasDesign {
            id: "sample".into(),
            name: "Sample".into(),
            width: width.max(40),
            height: height.max(40),
            round: false,
            background_color: Rgb::new(0x0b, 0x0d, 0x12),
            background: None,
            layers: vec![layer],
            updated_at: 0,
        };
        let jpeg = render_thumbnail_jpeg(&design)?;
        Ok(to_data_url(&jpeg))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// Exports a saved design as a `.zip` with `design.json` and every HTML widget it uses.
#[tauri::command]
pub async fn export_canvas_zip(id: String, zip_path: String) -> Result<(), ApiError> {
    validate_id(&id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = canvases_dir()?;
        let sum = read_summary(&dir, &id)?;
        let mut widgets = Vec::new();
        for layer in &sum.design.layers {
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
        let json = serde_json::to_string_pretty(&sum.design)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        zerorgb_html::export_design_bundle(&json, &widgets, std::path::Path::new(&zip_path))
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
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

fn resolve_design_background(val: &mut serde_json::Value, dir: &std::path::Path) {
    if let Some(bg) = val.get("background").and_then(|v| v.as_str()) {
        let p = dir.join(bg);
        if p.is_file() {
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "background".into(),
                    serde_json::Value::String(p.to_string_lossy().into_owned()),
                );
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
                        resolve_design_background(&mut val, &dir);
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
    render_thumbnail_jpeg(&design).ok().map(|b| to_data_url(&b))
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
                    resolve_design_background(&mut val, &dir);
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
            let jpeg = render_design_jpeg(d, edge).unwrap();
            std::fs::write(out.join(format!("{i}.jpg")), jpeg).unwrap();
        }
    }
}
