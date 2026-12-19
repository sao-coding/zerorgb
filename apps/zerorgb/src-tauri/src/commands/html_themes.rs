//! Tauri commands for HTML/CSS LCD themes (`%APPDATA%\zerorgb\html-themes`).

use crate::{system, AppState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_html::{
    export_theme_zip, import_theme_zip, load_example_theme, load_theme, preview_html_jpeg,
    save_theme, seed_example_themes, validate_theme_id, AnimationPlan, Diagnostic, HtmlError,
    HtmlRenderer, NowCtx, ScreenCtx, SensorInput, TemplateContext, ThemeManifest, ThemePackage,
    ThemeTarget,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlThemeSummary {
    pub manifest: ThemeManifest,
    pub thumbnail_data_url: Option<String>,
    pub has_animations: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlThemeSource {
    pub manifest: ThemeManifest,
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

fn themes_dir() -> Result<PathBuf, ApiError> {
    let base = system::config_dir().ok_or_else(|| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.configUnavailable",
            "config directory unavailable",
        )
    })?;
    let dir = base.join("html-themes");
    let _ = seed_example_themes(&dir);
    Ok(dir)
}

fn map_html_err(err: HtmlError) -> ApiError {
    match &err {
        HtmlError::NotFound(_) => ApiError::with_key(
            ErrorCode::NotFound,
            "errors.html.themeNotFound",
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
        HtmlError::InvalidTheme(_)
        | HtmlError::Template { .. }
        | HtmlError::OutputTooLarge { .. } => ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.html.invalidTheme",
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

fn sample_context(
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
            key: "system:cpu.power".into(),
            value: 65.0,
            unit: SensorUnit::Watts,
            label: "CPU Power".into(),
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
            key: "system:ram.load".into(),
            value: 52.0,
            unit: SensorUnit::Percent,
            label: "RAM Load".into(),
        },
    ];
    TemplateContext::build(screen, NowCtx::from_local(), &readings, params)
}

fn target_thumbnail_screen(manifest: &ThemeManifest) -> ScreenCtx {
    for t in &manifest.targets {
        if let ThemeTarget::Exact { width, height } = t {
            let round = manifest
                .targets
                .iter()
                .any(|x| matches!(x, ThemeTarget::Aspect { aspect } if aspect == "round"));
            return ScreenCtx {
                width: (*width).max(16),
                height: (*height).max(16),
                round,
            };
        }
    }
    let round = manifest
        .targets
        .iter()
        .any(|x| matches!(x, ThemeTarget::Aspect { aspect } if aspect == "round"));
    ScreenCtx {
        width: 320,
        height: 320,
        round,
    }
}

#[tauri::command]
pub async fn list_html_themes(
    state: State<'_, AppState>,
) -> Result<Vec<HtmlThemeSummary>, ApiError> {
    let dir = themes_dir()?;
    let rt = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(out);
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || !path.join("theme.html").is_file() {
                continue;
            }
            let Ok(pkg) = load_theme(&path) else {
                continue;
            };
            let screen = target_thumbnail_screen(&pkg.manifest);
            let params = pkg.manifest.default_params_map();
            let ctx = if let Some(rt) = &rt {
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
            } else {
                sample_context(None, screen, params)
            };
            let has_animations = zerorgb_html::analyze_css_animations(&[&pkg.css, &pkg.html])
                != AnimationPlan::Static;
            let manifest = pkg.manifest.clone();
            let thumbnail_data_url = preview_html_jpeg(pkg, &ctx, 0, 75)
                .ok()
                .map(|(jpeg, _)| to_data_url(&jpeg));
            out.push(HtmlThemeSummary {
                manifest,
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
pub async fn get_html_theme(id: String) -> Result<HtmlThemeSource, ApiError> {
    validate_theme_id(&id).map_err(map_html_err)?;
    let dir = themes_dir()?.join(&id);
    let pkg = load_theme(&dir).map_err(map_html_err)?;
    Ok(HtmlThemeSource {
        manifest: pkg.manifest,
        html: pkg.html,
        css: pkg.css,
    })
}

#[tauri::command]
pub async fn save_html_theme(
    manifest: ThemeManifest,
    html: String,
    css: String,
) -> Result<Vec<Diagnostic>, ApiError> {
    let dir = themes_dir()?.join(&manifest.id);
    save_theme(&dir, &manifest, &html, &css).map_err(map_html_err)?;

    let pkg = ThemePackage {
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
                diags.push(e.to_diagnostic(Some("theme.html")));
                Ok(diags)
            } else {
                Ok(renderer.diagnostics().to_vec())
            }
        }
        Err(e) => Ok(vec![e.to_diagnostic(Some("theme.html"))]),
    }
}

#[tauri::command]
pub async fn create_html_theme(
    id: String,
    name: String,
    example_id: Option<String>,
) -> Result<ThemeManifest, ApiError> {
    validate_theme_id(&id).map_err(map_html_err)?;
    let dest = themes_dir()?.join(&id);
    if dest.exists() {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.html.themeExists",
            format!("theme '{id}' already exists"),
        ));
    }

    let base = example_id
        .as_deref()
        .and_then(load_example_theme)
        .unwrap_or_else(|| load_example_theme("square-stats").expect("built-in example"));

    let mut manifest = base.manifest;
    manifest.id = id;
    manifest.name = if name.trim().is_empty() {
        manifest.id.clone()
    } else {
        name.trim().to_owned()
    };

    save_theme(&dest, &manifest, &base.html, &base.css).map_err(map_html_err)?;
    Ok(manifest)
}

#[tauri::command]
pub async fn import_html_theme(zip_path: String) -> Result<ThemeManifest, ApiError> {
    let root = themes_dir()?;
    let path = PathBuf::from(zip_path);
    tauri::async_runtime::spawn_blocking(move || {
        import_theme_zip(&path, &root).map_err(map_html_err)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn export_html_theme(id: String, zip_path: String) -> Result<(), ApiError> {
    validate_theme_id(&id).map_err(map_html_err)?;
    let theme_dir = themes_dir()?.join(&id);
    let out = PathBuf::from(zip_path);
    tauri::async_runtime::spawn_blocking(move || {
        export_theme_zip(&theme_dir, &out).map_err(map_html_err)
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, format!("task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_html_theme(id: String) -> Result<(), ApiError> {
    validate_theme_id(&id).map_err(map_html_err)?;
    let dir = themes_dir()?.join(&id);
    if !dir.exists() {
        return Err(ApiError::with_key(
            ErrorCode::NotFound,
            "errors.html.themeNotFound",
            format!("theme '{id}' not found"),
        ));
    }
    std::fs::remove_dir_all(&dir)
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("delete theme: {e}")))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn preview_html(
    state: State<'_, AppState>,
    theme_id: Option<String>,
    html: Option<String>,
    css: Option<String>,
    manifest: Option<ThemeManifest>,
    params: Option<serde_json::Map<String, serde_json::Value>>,
    width: u32,
    height: u32,
    round: bool,
    time_ms: Option<u64>,
) -> Result<HtmlPreviewResult, ApiError> {
    let dir = themes_dir()?;
    let pkg = if let (Some(h), c, Some(m)) = (html, css, manifest) {
        let theme_dir = dir.join(&m.id);
        ThemePackage {
            manifest: m,
            html: h,
            css: c.unwrap_or_default(),
            dir: theme_dir.is_dir().then_some(theme_dir),
        }
    } else {
        let id = theme_id.ok_or_else(|| {
            ApiError::with_key(
                ErrorCode::InvalidArgument,
                "errors.html.themeNotFound",
                "theme_id or source required",
            )
        })?;
        validate_theme_id(&id).map_err(map_html_err)?;
        load_theme(&dir.join(&id)).map_err(map_html_err)?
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
                    errors: vec![e.to_diagnostic(Some("theme.html"))],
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
                errors.push(e.to_diagnostic(Some("theme.html")));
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
