//! HTML/CSS widget management, preview rendering, and renderer sidecar installation.

use crate::events::DownloadProgress;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::path::Path;
use std::time::Duration;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::AppPaths;
use zerorgb_html::{
    analyze_css_animations, encode_rgba_png, export_widget_package_bytes, import_widget_zip_bytes,
    load_example_widget, load_widget, save_widget, validate_widget_id, AnimationPlan, Diagnostic,
    DiagnosticKind, HtmlError, NowCtx, ScreenCtx, SensorInput, TemplateContext, WidgetManifest,
    WidgetPackage,
};
use zerorgb_runtime::sensors::SensorHub;
use zerorgb_runtime::{html_sidecar, HtmlEngineStatus, SidecarError};

/// Summary entry returned when listing installed and built-in HTML widgets.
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

/// Full widget source returned for the HTML/CSS widget editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlWidgetSource {
    pub manifest: WidgetManifest,
    pub built_in: bool,
    pub installed: bool,
    pub html: String,
    pub css: String,
}

/// Result of rendering a live or sample HTML widget preview.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HtmlPreviewResult {
    pub jpeg_data_url: Option<String>,
    pub errors: Vec<Diagnostic>,
    pub render_ms: Option<f64>,
    pub animation_plan: String,
    pub engine_missing: bool,
}

/// Request parameters for rendering an HTML widget preview.
#[derive(Debug, Clone, Deserialize)]
pub struct HtmlPreviewRequest {
    pub widget_id: Option<String>,
    pub html: Option<String>,
    pub css: Option<String>,
    pub manifest: Option<WidgetManifest>,
    pub params: Option<serde_json::Map<String, serde_json::Value>>,
    pub width: u32,
    pub height: u32,
    pub round: bool,
    pub time_ms: Option<u64>,
}

/// Map a [`HtmlError`] into a localized [`ApiError`].
pub fn map_html_err(err: HtmlError) -> ApiError {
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

fn to_png_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// Build a [`TemplateContext`] using live readings from `sensors` if non-empty, otherwise sample
/// readings for previews and the widget editor.
pub fn sample_context(
    sensors: Option<&SensorHub>,
    screen: ScreenCtx,
    params: serde_json::Map<String, serde_json::Value>,
) -> TemplateContext {
    if let Some(hub) = sensors {
        let ctx = zerorgb_runtime::build_html_context(hub, screen.clone(), params.clone());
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

/// Find an installed widget under `paths.widgets_dir`, or fall back to a built-in example.
/// Returns `(package, built_in, installed)`.
pub fn find_widget(paths: &AppPaths, id: &str) -> Result<(WidgetPackage, bool, bool), ApiError> {
    validate_widget_id(id).map_err(map_html_err)?;
    let built_in = load_example_widget(id).is_some();
    let dir = paths.widgets_dir.join(id);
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

/// List all installed and built-in HTML widgets with optional preview thumbnails.
pub fn list_html_widgets(
    paths: &AppPaths,
    sensors: Option<&SensorHub>,
    store: &zerorgb_store::Store,
) -> Vec<HtmlWidgetSummary> {
    let store_installed =
        zerorgb_store::InstalledFile::load(&store.config().store_dir().join("installed.json"));
    let mut found: Vec<(WidgetPackage, bool, bool)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&paths.widgets_dir) {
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
        let ctx = sample_context(sensors, screen, params);
        let has_animations =
            analyze_css_animations(&[&pkg.css, &pkg.html]) != AnimationPlan::Static;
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
        let thumbnail_data_url = if html_sidecar().is_available() {
            html_sidecar()
                .check(&pkg, &ctx, 0, 10)
                .ok()
                .and_then(|out| out.image)
                .and_then(|rgba| encode_rgba_png(&rgba).ok())
                .map(|png| to_png_data_url(&png))
        } else {
            None
        };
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
    out
}

/// Load a widget's manifest and HTML/CSS source by id.
pub fn get_html_widget(paths: &AppPaths, id: &str) -> Result<HtmlWidgetSource, ApiError> {
    let (pkg, built_in, installed) = find_widget(paths, id)?;
    Ok(HtmlWidgetSource {
        manifest: pkg.manifest,
        built_in,
        installed,
        html: pkg.html,
        css: pkg.css,
    })
}

/// Save a widget into `paths.widgets_dir/<id>`, mark it local in `store`, and return sidecar
/// diagnostics if the render engine is available.
pub fn save_html_widget(
    paths: &AppPaths,
    store: &zerorgb_store::Store,
    manifest: WidgetManifest,
    html: String,
    css: String,
) -> Result<Vec<Diagnostic>, ApiError> {
    let dir = paths.widgets_dir.join(&manifest.id);
    save_widget(&dir, &manifest, &html, &css).map_err(map_html_err)?;
    let _ = store.mark_widget_local(&manifest.id);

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
    let ctx = sample_context(None, screen, pkg.manifest.default_params_map());
    if !html_sidecar().is_available() {
        return Ok(Vec::new());
    }
    match html_sidecar().check(&pkg, &ctx, 0, 10) {
        Ok(out) => Ok(out.diagnostics),
        Err(SidecarError::Missing) => Ok(Vec::new()),
        Err(SidecarError::Render { message, line }) => Ok(vec![Diagnostic {
            kind: DiagnosticKind::Render,
            message,
            line,
            file: Some("widget.html".into()),
        }]),
        Err(e) => Ok(vec![Diagnostic {
            kind: DiagnosticKind::Render,
            message: e.to_string(),
            line: None,
            file: Some("widget.html".into()),
        }]),
    }
}

/// Create a new local widget from a built-in example template.
pub fn create_html_widget(
    paths: &AppPaths,
    id: String,
    name: String,
    example_id: Option<String>,
) -> Result<WidgetManifest, ApiError> {
    validate_widget_id(&id).map_err(map_html_err)?;
    let dest = paths.widgets_dir.join(&id);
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

/// Import a `.zip` widget package from raw bytes into `paths.widgets_dir` and mark it local.
pub fn import_html_widget_bytes(
    paths: &AppPaths,
    store: &zerorgb_store::Store,
    zip_bytes: &[u8],
) -> Result<WidgetManifest, ApiError> {
    let manifest = import_widget_zip_bytes(zip_bytes, &paths.widgets_dir).map_err(map_html_err)?;
    let _ = store.mark_widget_local(&manifest.id);
    Ok(manifest)
}

/// Export an installed or built-in widget package as `.zip` bytes.
pub fn export_html_widget_bytes(paths: &AppPaths, id: &str) -> Result<Vec<u8>, ApiError> {
    validate_widget_id(id).map_err(map_html_err)?;
    let (pkg, _, _) = find_widget(paths, id)?;
    export_widget_package_bytes(&pkg).map_err(map_html_err)
}

/// Delete an installed widget directory from `paths.widgets_dir`.
pub fn delete_html_widget(paths: &AppPaths, id: &str) -> Result<(), ApiError> {
    validate_widget_id(id).map_err(map_html_err)?;
    let dir = paths.widgets_dir.join(id);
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

/// Render a preview PNG data-URL and diagnostics for an HTML widget.
pub fn preview_html(
    paths: &AppPaths,
    sensors: Option<&SensorHub>,
    req: HtmlPreviewRequest,
) -> Result<HtmlPreviewResult, ApiError> {
    let pkg = if let (Some(h), c, Some(m)) = (req.html, req.css, req.manifest) {
        let widget_dir = paths.widgets_dir.join(&m.id);
        WidgetPackage {
            manifest: m,
            html: h,
            css: c.unwrap_or_default(),
            dir: widget_dir.is_dir().then_some(widget_dir),
        }
    } else {
        let id = req.widget_id.ok_or_else(|| {
            ApiError::with_key(
                ErrorCode::InvalidArgument,
                "errors.html.widgetNotFound",
                "widget_id or source required",
            )
        })?;
        find_widget(paths, &id)?.0
    };

    let merged_params = pkg.manifest.merged_params(&req.params.unwrap_or_default());
    let screen = ScreenCtx {
        width: req.width.clamp(16, 4096),
        height: req.height.clamp(16, 4096),
        round: req.round,
    };
    let ctx = sample_context(sensors, screen, merged_params);
    let t_ms = req.time_ms.unwrap_or(0);

    let plan = analyze_css_animations(&[&pkg.css, &pkg.html]);
    if !html_sidecar().is_available() {
        return Ok(HtmlPreviewResult {
            jpeg_data_url: None,
            errors: Vec::new(),
            render_ms: None,
            animation_plan: format!("{plan:?}"),
            engine_missing: true,
        });
    }
    Ok(match html_sidecar().check(&pkg, &ctx, t_ms, 10) {
        Ok(out) => {
            let jpeg_data_url = out
                .image
                .and_then(|rgba| encode_rgba_png(&rgba).ok())
                .map(|buf| to_png_data_url(&buf));
            HtmlPreviewResult {
                jpeg_data_url,
                errors: out.diagnostics,
                render_ms: out.render_ms,
                animation_plan: format!("{:?}", out.animation_plan),
                engine_missing: false,
            }
        }
        Err(SidecarError::Missing) => HtmlPreviewResult {
            jpeg_data_url: None,
            errors: Vec::new(),
            render_ms: None,
            animation_plan: format!("{plan:?}"),
            engine_missing: true,
        },
        Err(SidecarError::Render { message, line }) => HtmlPreviewResult {
            jpeg_data_url: None,
            errors: vec![Diagnostic {
                kind: DiagnosticKind::Render,
                message,
                line,
                file: Some("widget.html".into()),
            }],
            render_ms: None,
            animation_plan: format!("{plan:?}"),
            engine_missing: false,
        },
        Err(e) => HtmlPreviewResult {
            jpeg_data_url: None,
            errors: vec![Diagnostic {
                kind: DiagnosticKind::Render,
                message: e.to_string(),
                line: None,
                file: Some("widget.html".into()),
            }],
            render_ms: None,
            animation_plan: format!("{plan:?}"),
            engine_missing: false,
        },
    })
}

/// Sample [`TemplateContext`] for a wide screen using live or sample readings.
pub fn html_context_sample(sensors: Option<&SensorHub>) -> TemplateContext {
    let screen = ScreenCtx {
        width: 1920,
        height: 480,
        round: false,
    };
    sample_context(sensors, screen, serde_json::Map::new())
}

/// Current status of the `zerorgb-html-renderer` sidecar.
pub fn html_engine_status() -> HtmlEngineStatus {
    html_sidecar().status()
}

/// Download, verify, and install the `zerorgb-html-renderer` sidecar binary to `target`.
pub fn html_engine_download(
    target: &Path,
    on_progress: impl Fn(DownloadProgress),
) -> Result<HtmlEngineStatus, ApiError> {
    let version = env!("CARGO_PKG_VERSION");
    let asset_name = format!(
        "zerorgb-html-renderer-{version}-{}",
        crate::platform::RENDERER_ASSET_SUFFIX
    );
    let url = std::env::var("ZERORGB_HTML_RENDERER_URL").unwrap_or_else(|_| {
        format!("https://github.com/sao-coding/zerorgb/releases/download/v{version}/{asset_name}")
    });
    let sig_url = format!("{url}.minisig");

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("zerorgb/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();

    let mut sig_resp = agent.get(&sig_url).call().map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.engineDownloadFailed",
            format!("failed to download renderer signature ({sig_url}): {e}"),
        )
    })?;
    let sig_bytes = sig_resp
        .body_mut()
        .with_config()
        .limit(16 * 1024)
        .read_to_vec()
        .map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.html.engineDownloadFailed",
                format!("failed to read renderer signature: {e}"),
            )
        })?;
    let sig_text = String::from_utf8(sig_bytes).map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.engineVerifyFailed",
            format!("invalid renderer signature text: {e}"),
        )
    })?;

    let mut exe_resp = agent.get(&url).call().map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.engineDownloadFailed",
            format!("failed to download renderer ({url}): {e}"),
        )
    })?;
    let total = exe_resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    const MAX_ENGINE_BYTES: usize = 64 * 1024 * 1024;
    let mut exe_bytes = Vec::with_capacity(total.unwrap_or(10 * 1024 * 1024) as usize);
    let mut reader = exe_resp.body_mut().as_reader();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk).map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.html.engineDownloadFailed",
                format!("failed reading renderer download: {e}"),
            )
        })?;
        if n == 0 {
            break;
        }
        if exe_bytes.len() + n > MAX_ENGINE_BYTES {
            return Err(ApiError::with_key(
                ErrorCode::Internal,
                "errors.html.engineDownloadFailed",
                "renderer binary exceeds maximum allowed size",
            ));
        }
        exe_bytes.extend_from_slice(&chunk[..n]);
        on_progress(DownloadProgress {
            downloaded: exe_bytes.len() as u64,
            total,
        });
    }

    zerorgb_store::verify_signature(zerorgb_store::INDEX_PUBKEY, &exe_bytes, &sig_text).map_err(
        |e| {
            ApiError::with_key(
                ErrorCode::InvalidArgument,
                "errors.html.engineVerifyFailed",
                format!("renderer signature verification failed: {e}"),
            )
        },
    )?;

    html_sidecar().shutdown();
    zerorgb_store::write_atomic(target, &exe_bytes).map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.engineInstallFailed",
            format!("failed to write renderer to {}: {e}", target.display()),
        )
    })?;
    crate::platform::make_executable(target).map_err(|e| {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.html.engineInstallFailed",
            format!("failed to make {} executable: {e}", target.display()),
        )
    })?;
    html_sidecar().notify_installed();
    Ok(html_sidecar().status())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store(paths: &AppPaths) -> zerorgb_store::Store {
        zerorgb_store::Store::new(zerorgb_store::StoreConfig::from_paths(paths, "0.3.2", "1"))
    }

    #[test]
    fn widget_crud_and_zip_bytes_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let store = test_store(&paths);

        // Built-in widget can be loaded, exported as bytes, and listed.
        let (pkg, built_in, installed) = find_widget(&paths, "ring").unwrap();
        assert!(built_in && !installed);
        assert_eq!(pkg.manifest.id, "ring");

        let created = create_html_widget(
            &paths,
            "my-widget".into(),
            "My Widget".into(),
            Some("ring".into()),
        )
        .unwrap();
        assert_eq!(created.id, "my-widget");
        assert_eq!(created.name, "My Widget");

        // Duplicate create fails.
        assert!(create_html_widget(&paths, "my-widget".into(), "Dup".into(), None).is_err());

        let src = get_html_widget(&paths, "my-widget").unwrap();
        assert!(src.installed && !src.built_in);
        let diags = save_html_widget(
            &paths,
            &store,
            src.manifest.clone(),
            "<div>{{ sensors['system:cpu.temp'] }}</div>".into(),
            src.css.clone(),
        )
        .unwrap();
        assert_eq!(diags, Vec::<zerorgb_html::Diagnostic>::new());

        let zip_bytes = export_html_widget_bytes(&paths, "my-widget").unwrap();
        delete_html_widget(&paths, "my-widget").unwrap();
        assert!(get_html_widget(&paths, "my-widget").is_err());

        let reimported = import_html_widget_bytes(&paths, &store, &zip_bytes).unwrap();
        assert_eq!(reimported.id, "my-widget");

        let list = list_html_widgets(&paths, None, &store);
        assert!(list
            .iter()
            .any(|w| w.manifest.id == "my-widget" && w.installed));
        assert!(list.iter().any(|w| w.manifest.id == "ring" && w.built_in));
    }
}
