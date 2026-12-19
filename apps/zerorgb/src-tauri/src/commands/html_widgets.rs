//! Tauri commands for HTML/CSS widgets (`%APPDATA%\zerorgb\widgets`): the installed packages,
//! the built-in examples, the code editor and live preview.

use crate::{system, AppState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_html::{
    export_widget_package, import_widget_zip, load_example_widget, load_widget, preview_html_jpeg,
    save_widget, validate_widget_id, AnimationPlan, Diagnostic, HtmlError, HtmlRenderer, NowCtx,
    ScreenCtx, SensorInput, TemplateContext, WidgetManifest, WidgetPackage,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlWidgetSummary {
    pub manifest: WidgetManifest,
    /// Shipped with the app (an installed copy with the same id overrides it).
    pub built_in: bool,
    /// An installed copy exists (so the widget can be edited and reset).
    pub installed: bool,
    /// Origin classification (`bundled`, `store`, or `local`).
    pub source: zerorgb_store::Source,
    pub thumbnail_data_url: Option<String>,
    pub has_animations: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlWidgetSource {
    pub manifest: WidgetManifest,
    pub built_in: bool,
    pub installed: bool,
    pub html: String,
    pub css: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlPreviewResult {
    pub jpeg_data_url: Option<String>,
    pub errors: Vec<Diagnostic>,
    pub render_ms: Option<f64>,
    pub animation_plan: String,
}

pub(crate) fn widgets_dir() -> Result<PathBuf, ApiError> {
    let base = system::config_dir().ok_or_else(|| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.configUnavailable",
            "config directory unavailable",
        )
    })?;
    Ok(base.join("widgets"))
}

fn map_html_err(err: HtmlError) -> ApiError {
    match &err {
        HtmlError::NotFound(_) => ApiError::with_key(
            ErrorCode::NotFound,
            "errors.html.widgetNotFound",
            err.to_string(),
        ),
        HtmlError::UnsafePath(_) => ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.html.unsafePath",
            err.to_string(),
        ),
        HtmlError::InvalidZip(_) => ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.html.invalidZip",
            err.to_string(),
        ),
        HtmlError::InvalidWidget(_)
        | HtmlError::Template { .. }
        | HtmlError::OutputTooLarge { .. } => ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.html.invalidWidget",
            err.to_string(),
        ),
        HtmlError::Timeout(_) | HtmlError::Render(_) | HtmlError::Io(_) => ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.renderFailed",
            err.to_string(),
        ),
    }
}

fn to_data_url(jpeg: &[u8]) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    )
}

pub(crate) fn sample_context(
    state: Option<&AppState>,
    screen: ScreenCtx,
    params: serde_json::Map<String, serde_json::Value>,
) -> TemplateContext {
    if let Some(rt) = state.and_then(|s| s.runtime.as_ref()) {
        let ctx = zerorgb_runtime::build_html_context(rt.sensors(), screen.clone(), params.clone());
        if !ctx.sensors.is_empty() {
            return ctx;
        }
    }
    let readings = [
        SensorInput {
            key: "system:cpu.temp".into(),
            value: 54.0,
            unit: SensorUnit::Celsius,
            label: "CPU Temp".into(),
        },
        SensorInput {
            key: "system:cpu.load".into(),
            value: 32.0,
            unit: SensorUnit::Percent,
            label: "CPU Load".into(),
        },
        SensorInput {
            key: "gpu0:temp".into(),
            value: 62.0,
            unit: SensorUnit::Celsius,
            label: "GPU Temp".into(),
        },
        SensorInput {
            key: "gpu0:load".into(),
            value: 48.0,
            unit: SensorUnit::Percent,
            label: "GPU Load".into(),
        },
        SensorInput {
            key: "gpu0:power".into(),
            value: 145.0,
            unit: SensorUnit::Watts,
            label: "GPU Power".into(),
        },
        SensorInput {
            key: "gpu0:fan".into(),
            value: 41.0,
            unit: SensorUnit::Percent,
            label: "GPU Fan".into(),
        },
        SensorInput {
            key: "system:ram.load".into(),
            value: 52.0,
            unit: SensorUnit::Percent,
            label: "RAM Load".into(),
        },
    ];
    TemplateContext::build(screen, NowCtx::from_local(), &readings, params)
}

/// Installed package if there is one, otherwise the built-in example with that id.
pub(crate) fn find_widget(id: &str) -> Result<(WidgetPackage, bool, bool), ApiError> {
    validate_widget_id(id).map_err(map_html_err)?;
    let built_in = load_example_widget(id).is_some();
    let dir = widgets_dir()?.join(id);
    if dir.join("widget.html").is_file() {
        return Ok((load_widget(&dir).map_err(map_html_err)?, built_in, true));
    }
    match load_example_widget(id) {
        Some(pkg) => Ok((pkg, true, false)),
        None => Err(ApiError::with_key(
            ErrorCode::NotFound,
            "errors.html.widgetNotFound",
            format!("widget '{id}' not found"),
        )),
    }
}

fn widget_screen(manifest: &WidgetManifest) -> ScreenCtx {
    ScreenCtx {
        width: manifest.default_size.w.clamp(16, 4096),
        height: manifest.default_size.h.clamp(16, 4096),
        round: false,
    }
}

#[tauri::command]
pub async fn list_html_widgets(
    state: State<'_, AppState>,
    store: State<'_, super::store::StoreState>,
) -> Result<Vec<HtmlWidgetSummary>, ApiError> {
    let dir = widgets_dir()?;
    let rt = state.runtime.clone();
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store_installed =
            zerorgb_store::InstalledFile::load(&store.config().store_dir().join("installed.json"));
        let mut found: Vec<(WidgetPackage, bool, bool)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() || !path.join("widget.html").is_file() {
                    continue;
                }
                if let Ok(pkg) = load_widget(&path) {
                    let built_in = load_example_widget(&pkg.manifest.id).is_some();
                    found.push((pkg, built_in, true));
                }
            }
        }
        for def in zerorgb_html::example_widgets() {
            if !found.iter().any(|(p, _, _)| p.manifest.id == def.id) {
                if let Some(pkg) = load_example_widget(def.id) {
                    found.push((pkg, true, false));
                }
            }
        }
        let mut out = Vec::new();
        for (pkg, built_in, installed) in found {
            let screen = widget_screen(&pkg.manifest);
            let params = pkg.manifest.default_params_map();
            let ctx = match &rt {
                Some(rt) => {
                    let c = zerorgb_runtime::build_html_context(
                        rt.sensors(),
                        screen.clone(),
                        params.clone(),
                    );
                    if c.sensors.is_empty() {
                        sample_context(None, screen, params)
                    } else {
                        c
                    }
                }
                None => sample_context(None, screen, params),
            };
            let has_animations = zerorgb_html::analyze_css_animations(&[&pkg.css, &pkg.html])
                != AnimationPlan::Static;
            let manifest = pkg.manifest.clone();
            let source = if installed {
                if store_installed.widgets.iter().any(|r| r.id == manifest.id) {
                    zerorgb_store::Source::Store
                } else {
                    zerorgb_store::Source::Local
                }
            } else {
                zerorgb_store::Source::Bundled
            };
            let thumbnail_data_url = preview_html_jpeg(pkg, &ctx, 0, 75)
                .ok()
                .map(|(jpeg, _)| to_data_url(&jpeg));
            out.push(HtmlWidgetSummary {
                manifest,
                built_in,
                installed,
                source,
                thumbnail_data_url,
                has_animations,
            });
        }
        out.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        Ok(out)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn get_html_widget(id: String) -> Result<HtmlWidgetSource, ApiError> {
    let (pkg, built_in, installed) = find_widget(&id)?;
    Ok(HtmlWidgetSource {
        manifest: pkg.manifest,
        built_in,
        installed,
        html: pkg.html,
        css: pkg.css,
    })
}

#[tauri::command]
pub async fn save_html_widget(
    store: State<'_, super::store::StoreState>,
    manifest: WidgetManifest,
    html: String,
    css: String,
) -> Result<Vec<Diagnostic>, ApiError> {
    let dir = widgets_dir()?.join(&manifest.id);
    save_widget(&dir, &manifest, &html, &css).map_err(map_html_err)?;
    let _ = store.0.mark_widget_local(&manifest.id);

    let pkg = WidgetPackage {
        manifest,
        html,
        css,
        dir: Some(dir),
    };
    let screen = ScreenCtx {
        width: 320,
        height: 320,
        round: false,
    };
    let ctx = sample_context(None, screen.clone(), pkg.manifest.default_params_map());
    match HtmlRenderer::new(pkg, screen, 10) {
        Ok(mut renderer) => {
            if let Err(e) = renderer.render_rgba(&ctx, 0) {
                let mut diags = renderer.diagnostics().to_vec();
                diags.push(e.to_diagnostic(Some("widget.html")));
                Ok(diags)
            } else {
                Ok(renderer.diagnostics().to_vec())
            }
        }
        Err(e) => Ok(vec![e.to_diagnostic(Some("widget.html"))]),
    }
}

#[tauri::command]
pub async fn create_html_widget(
    id: String,
    name: String,
    example_id: Option<String>,
) -> Result<WidgetManifest, ApiError> {
    validate_widget_id(&id).map_err(map_html_err)?;
    let dest = widgets_dir()?.join(&id);
    if dest.exists() {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.html.widgetExists",
            format!("widget '{id}' already exists"),
        ));
    }

    let base = example_id
        .as_deref()
        .and_then(load_example_widget)
        .unwrap_or_else(|| load_example_widget("stat-card").expect("built-in example"));

    let mut manifest = base.manifest;
    manifest.id = id;
    manifest.name = if name.trim().is_empty() {
        manifest.id.clone()
    } else {
        name.trim().to_owned()
    };

    save_widget(&dest, &manifest, &base.html, &base.css).map_err(map_html_err)?;
    Ok(manifest)
}

#[tauri::command]
pub async fn import_html_widget(
    store: State<'_, super::store::StoreState>,
    zip_path: String,
) -> Result<WidgetManifest, ApiError> {
    let root = widgets_dir()?;
    let path = PathBuf::from(zip_path);
    let store = store.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let manifest = import_widget_zip(&path, &root).map_err(map_html_err)?;
        let _ = store.mark_widget_local(&manifest.id);
        Ok(manifest)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn export_html_widget(id: String, zip_path: String) -> Result<(), ApiError> {
    validate_widget_id(&id).map_err(map_html_err)?;
    let (pkg, _, _) = find_widget(&id)?;
    let out = PathBuf::from(zip_path);
    tauri::async_runtime::spawn_blocking(move || {
        export_widget_package(&pkg, &out).map_err(map_html_err)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_html_widget(id: String) -> Result<(), ApiError> {
    validate_widget_id(&id).map_err(map_html_err)?;
    let dir = widgets_dir()?.join(&id);
    if !dir.exists() {
        return Err(ApiError::with_key(
            ErrorCode::NotFound,
            "errors.html.widgetNotFound",
            format!("widget '{id}' is not installed"),
        ));
    }
    std::fs::remove_dir_all(&dir)
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("delete widget: {e}")))?;
    Ok(())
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
    let dir = widgets_dir()?;
    let pkg = if let (Some(h), c, Some(m)) = (html, css, manifest) {
        let widget_dir = dir.join(&m.id);
        WidgetPackage {
            manifest: m,
            html: h,
            css: c.unwrap_or_default(),
            dir: widget_dir.is_dir().then_some(widget_dir),
        }
    } else {
        let id = widget_id.ok_or_else(|| {
            ApiError::with_key(
                ErrorCode::InvalidArgument,
                "errors.html.widgetNotFound",
                "widget_id or source required",
            )
        })?;
        find_widget(&id)?.0
    };

    let merged_params = pkg.manifest.merged_params(&params.unwrap_or_default());
    let screen = ScreenCtx {
        width: width.clamp(16, 4096),
        height: height.clamp(16, 4096),
        round,
    };
    let ctx = sample_context(Some(&state), screen.clone(), merged_params);
    let t_ms = time_ms.unwrap_or(0);

    tauri::async_runtime::spawn_blocking(move || {
        let mut renderer = match HtmlRenderer::new(pkg, screen, 10) {
            Ok(r) => r,
            Err(e) => {
                return HtmlPreviewResult {
                    jpeg_data_url: None,
                    errors: vec![e.to_diagnostic(Some("widget.html"))],
                    render_ms: None,
                    animation_plan: "static".into(),
                };
            }
        };
        let plan = format!("{:?}", renderer.animation_plan());
        match renderer.render_rgba(&ctx, t_ms) {
            Ok(rgba) => {
                let jpeg_data_url = zerorgb_html::encode_rgba_jpeg(&rgba, 85)
                    .ok()
                    .map(|buf| to_data_url(&buf));
                HtmlPreviewResult {
                    jpeg_data_url,
                    errors: renderer.diagnostics().to_vec(),
                    render_ms: renderer.measured_render_ms(),
                    animation_plan: plan,
                }
            }
            Err(e) => {
                let mut errors = renderer.diagnostics().to_vec();
                errors.push(e.to_diagnostic(Some("widget.html")));
                HtmlPreviewResult {
                    jpeg_data_url: None,
                    errors,
                    render_ms: renderer.measured_render_ms(),
                    animation_plan: plan,
                }
            }
        }
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))
}

#[tauri::command]
pub async fn html_context_sample(state: State<'_, AppState>) -> Result<TemplateContext, ApiError> {
    let screen = ScreenCtx {
        width: 1920,
        height: 480,
        round: false,
    };
    Ok(sample_context(Some(&state), screen, serde_json::Map::new()))
}
