//! Validation and deterministic preview rendering for `widgets/<id>/` and `designs/<id>/`.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;
use zerorgb_core::display::{CanvasLayer, CanvasLayerKind, DisplayInfo, DisplayShape, ImageFormat};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;
use zerorgb_display::{preview_canvas_jpeg, CanvasKey, CanvasParams, GaugeKey};
use zerorgb_html::{
    load_example_widget, load_widget, DiagnosticKind, HtmlRenderer, NowCtx, ScreenCtx, SensorInput,
    TemplateContext, WidgetPackage,
};
use zerorgb_store::{
    collect_package_files, DesignManifestLite, DesignTarget, PackageKind, WidgetManifestLite,
    MAX_PREVIEW_PNG_BYTES,
};

fn sample_now() -> NowCtx {
    NowCtx {
        hour: 14,
        minute: 35,
        second: 0,
        hour12: 2,
        ampm: "PM".into(),
        year: 2026,
        month: 1,
        day: 1,
        weekday: "Thursday".into(),
        weekday_short: "Thu".into(),
        iso_date: "2026-01-01".into(),
    }
}

fn sample_inputs() -> Vec<SensorInput> {
    vec![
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
    ]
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

fn encode_png_capped(img: &image::DynamicImage) -> Result<Vec<u8>> {
    let (w, h) = (img.width(), img.height());
    let max_edge = 640u32;
    let scaled = if w > max_edge || h > max_edge {
        img.resize(max_edge, max_edge, image::imageops::FilterType::Triangle)
    } else {
        img.clone()
    };
    let mut buf = Vec::new();
    scaled
        .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
        .context("encode preview PNG")?;
    if buf.len() > MAX_PREVIEW_PNG_BYTES {
        bail!(
            "generated preview PNG exceeds {} bytes ({} bytes)",
            MAX_PREVIEW_PNG_BYTES,
            buf.len()
        );
    }
    Ok(buf)
}

fn render_widget_size(
    pkg: &WidgetPackage,
    w: u32,
    h: u32,
    round: bool,
) -> Result<image::RgbaImage> {
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        bail!("invalid render dimensions {w}x{h}");
    }
    let screen = ScreenCtx {
        width: w,
        height: h,
        round,
    };
    let ctx = TemplateContext::build(
        screen.clone(),
        sample_now(),
        &sample_inputs(),
        pkg.manifest.default_params_map(),
    );
    let mut renderer = HtmlRenderer::new(pkg.clone(), screen, 30)
        .with_context(|| format!("compile widget '{}' at {w}x{h}", pkg.manifest.id))?;
    let rgba = renderer
        .render_rgba(&ctx, 0)
        .with_context(|| format!("render widget '{}' at {w}x{h}", pkg.manifest.id))?;
    let fatal: Vec<_> = renderer
        .diagnostics()
        .iter()
        .filter(|d| {
            matches!(
                d.kind,
                DiagnosticKind::Template | DiagnosticKind::Asset | DiagnosticKind::Render
            )
        })
        .map(|d| d.message.clone())
        .collect();
    if !fatal.is_empty() {
        bail!(
            "widget '{}' diagnostics at {w}x{h}: {}",
            pkg.manifest.id,
            fatal.join("; ")
        );
    }
    Ok(rgba)
}

/// Validate a single widget folder and return a PNG preview if `preview.png` was not on disk.
pub fn validate_widget_dir(dir: &Path) -> Result<(String, Option<Vec<u8>>)> {
    let files = collect_package_files(dir).with_context(|| dir.display().to_string())?;
    let manifest_bytes = files
        .iter()
        .find(|f| f.path == "widget.json")
        .map(|f| f.data.as_slice())
        .with_context(|| format!("{}: missing widget.json", dir.display()))?;
    if !files.iter().any(|f| f.path == "widget.html") {
        bail!("{}: missing widget.html", dir.display());
    }
    let lite = WidgetManifestLite::parse(manifest_bytes)
        .with_context(|| format!("{}: invalid widget.json", dir.display()))?;

    let disk_preview = files.iter().find(|f| f.path == "preview.png");
    if let Some(p) = disk_preview {
        if p.data.len() > MAX_PREVIEW_PNG_BYTES {
            bail!("{}: preview.png exceeds 1 MB limit", dir.display());
        }
        image::load_from_memory_with_format(&p.data, image::ImageFormat::Png)
            .with_context(|| format!("{}: invalid preview.png", dir.display()))?;
    }

    let pkg = load_widget(dir).with_context(|| dir.display().to_string())?;
    let default_img = render_widget_size(&pkg, lite.default_size.w, lite.default_size.h, false)?;
    if let Some(min) = lite.min_size {
        render_widget_size(&pkg, min.w, min.h, false)?;
    }

    let generated_preview = if disk_preview.is_none() {
        Some(encode_png_capped(&image::DynamicImage::ImageRgba8(
            default_img,
        ))?)
    } else {
        None
    };

    Ok((lite.id, generated_preview))
}

#[derive(Debug, Deserialize)]
struct DesignWidgetDoc {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    #[serde(default)]
    rotation: f32,
    #[serde(default = "default_one")]
    opacity: f32,
    #[serde(default = "default_true")]
    visible: bool,
    kind: CanvasLayerKind,
}

fn default_one() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct DesignDoc {
    #[serde(default)]
    background_color: Rgb,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    widgets: Vec<DesignWidgetDoc>,
}

fn target_dimensions(t: &DesignTarget) -> Result<(u32, u32, bool)> {
    match t {
        DesignTarget::Size { width, height } => {
            if *width == 0 || *height == 0 || *width > 4096 || *height > 4096 {
                bail!("invalid target size {width}x{height}");
            }
            Ok((*width, *height, false))
        }
        DesignTarget::Aspect { aspect } => match aspect.as_str() {
            "wide" => Ok((1920, 480, false)),
            "square" => Ok((320, 320, false)),
            "round" => Ok((400, 400, true)),
            "portrait" => Ok((320, 480, false)),
            other => bail!("unknown target aspect {other:?}"),
        },
    }
}

fn resolve_widget_pkg(id: &str, widgets_dir: Option<&Path>) -> Result<WidgetPackage> {
    if let Some(root) = widgets_dir {
        let dir = root.join(id);
        if dir.join("widget.html").is_file() {
            return load_widget(&dir).with_context(|| format!("load widget '{id}'"));
        }
    }
    load_example_widget(id).with_context(|| format!("referenced HTML widget '{id}' not found"))
}

fn render_design_target(
    design_dir: &Path,
    doc: &DesignDoc,
    w: u32,
    h: u32,
    round: bool,
    widgets_dir: Option<&Path>,
    max_edge: u32,
) -> Result<Vec<u8>> {
    let layers: Vec<CanvasLayer> = doc
        .widgets
        .iter()
        .enumerate()
        .map(|(idx, item)| CanvasLayer {
            id: format!("w{idx}"),
            kind: item.kind.clone(),
            x: item.x * w as f32,
            y: item.y * h as f32,
            w: (item.w * w as f32).max(1.0),
            h: (item.h * h as f32).max(1.0),
            rotation: item.rotation,
            opacity: item.opacity,
            visible: item.visible,
            locked: false,
        })
        .collect();

    let mut overlays = Vec::new();
    for (idx, layer) in layers.iter().enumerate() {
        let CanvasLayerKind::Html { widget, params, .. } = &layer.kind else {
            continue;
        };
        let pkg = resolve_widget_pkg(widget, widgets_dir)?;
        let lw = (layer.w.round() as u32).clamp(16, 4096);
        let lh = (layer.h.round() as u32).clamp(16, 4096);
        let screen = ScreenCtx {
            width: lw,
            height: lh,
            round,
        };
        let merged = pkg.manifest.merged_params(params);
        let ctx = TemplateContext::build(screen.clone(), sample_now(), &sample_inputs(), merged);
        let mut renderer = HtmlRenderer::new(pkg, screen, 30)
            .with_context(|| format!("compile widget '{widget}' for design at {w}x{h}"))?;
        let rgba = renderer
            .render_rgba(&ctx, 0)
            .with_context(|| format!("render widget '{widget}' for design at {w}x{h}"))?;
        let fatal: Vec<_> = renderer
            .diagnostics()
            .iter()
            .filter(|d| {
                matches!(
                    d.kind,
                    DiagnosticKind::Template | DiagnosticKind::Asset | DiagnosticKind::Render
                )
            })
            .map(|d| d.message.clone())
            .collect();
        if !fatal.is_empty() {
            bail!(
                "widget '{widget}' diagnostics in design at {w}x{h}: {}",
                fatal.join("; ")
            );
        }
        overlays.push((idx, rgba));
    }

    let bg_path = doc.background.as_deref().map(|rel| {
        let p = design_dir.join(rel);
        if p.is_file() {
            p.to_string_lossy().into_owned()
        } else {
            rel.to_owned()
        }
    });

    let info = DisplayInfo {
        id: "validate".into(),
        name: "Validate".into(),
        width: w,
        height: h,
        shape: if round {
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

    let params = CanvasParams::new(doc.background_color, layers)
        .map(|p| p.with_background(bg_path.as_deref()))
        .map_err(|e| anyhow::anyhow!("canvas params: {e}"))?;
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
        params.needs_second().then_some(0),
        params.needs_date().then_some(20260101),
    );
    preview_canvas_jpeg(&info, &params, 0, &key, max_edge, &overlays)
        .map_err(|e| anyhow::anyhow!("render design at {w}x{h}: {e}"))
}

/// Validate a single design folder across all its targets and return a PNG preview if
/// `preview.png` was not on disk.
pub fn validate_design_dir(
    dir: &Path,
    widgets_dir: Option<&Path>,
) -> Result<(String, Option<Vec<u8>>)> {
    let files = collect_package_files(dir).with_context(|| dir.display().to_string())?;
    let manifest_bytes = files
        .iter()
        .find(|f| f.path == "design.json")
        .map(|f| f.data.as_slice())
        .with_context(|| format!("{}: missing design.json", dir.display()))?;
    let lite = DesignManifestLite::parse(manifest_bytes)
        .with_context(|| format!("{}: invalid design.json", dir.display()))?;
    if lite.targets.is_empty() {
        bail!("{}: design must declare at least one target", dir.display());
    }

    let disk_preview = files.iter().find(|f| f.path == "preview.png");
    if let Some(p) = disk_preview {
        if p.data.len() > MAX_PREVIEW_PNG_BYTES {
            bail!("{}: preview.png exceeds 1 MB limit", dir.display());
        }
        image::load_from_memory_with_format(&p.data, image::ImageFormat::Png)
            .with_context(|| format!("{}: invalid preview.png", dir.display()))?;
    }

    let doc: DesignDoc = serde_json::from_slice(manifest_bytes)
        .with_context(|| format!("{}: parse design widgets", dir.display()))?;

    let mut first_jpeg: Option<Vec<u8>> = None;
    for (idx, t) in lite.targets.iter().enumerate() {
        let (w, h, round) = target_dimensions(t)?;
        let jpeg = render_design_target(dir, &doc, w, h, round, widgets_dir, w.max(h).min(1920))?;
        if idx == 0 && disk_preview.is_none() {
            let preview_jpeg = if w.max(h) > 640 {
                render_design_target(dir, &doc, w, h, round, widgets_dir, 640)?
            } else {
                jpeg
            };
            first_jpeg = Some(preview_jpeg);
        }
    }

    let generated_preview = match first_jpeg {
        Some(jpeg) => {
            let img = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
                .context("decode rendered preview")?;
            Some(encode_png_capped(&img)?)
        }
        None => None,
    };

    Ok((lite.id, generated_preview))
}

pub fn validate_packages(
    widgets_dir: Option<&Path>,
    designs_dir: Option<&Path>,
) -> Result<BTreeMap<(PackageKind, String), Vec<u8>>> {
    let mut previews = BTreeMap::new();
    if let Some(wdir) = widgets_dir {
        let mut dirs: Vec<_> = std::fs::read_dir(wdir)?
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().is_dir())
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let (id, png) = validate_widget_dir(&dir)?;
            if let Some(png) = png {
                previews.insert((PackageKind::Widget, id), png);
            }
        }
    }
    if let Some(ddir) = designs_dir {
        let mut dirs: Vec<_> = std::fs::read_dir(ddir)?
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().is_dir())
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let (id, png) = validate_design_dir(&dir, widgets_dir)?;
            if let Some(png) = png {
                previews.insert((PackageKind::Design, id), png);
            }
        }
    }
    Ok(previews)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_widgets_and_designs_validate_and_render() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let widgets = root.join("widgets");
        let designs = root.join("designs");
        let previews = validate_packages(Some(&widgets), Some(&designs)).unwrap();
        assert!(previews.contains_key(&(PackageKind::Widget, "ring".into())));
        assert!(previews.contains_key(&(PackageKind::Design, "wide-dashboard".into())));
    }

    #[test]
    fn validation_fixtures_one_good_two_bad() {
        let tmp = tempfile::tempdir().unwrap();
        let wdir = tmp.path().join("widgets");
        let ddir = tmp.path().join("designs");

        // Good fixture: valid widget + design with license, valid template, valid size.
        let good_w = wdir.join("good-card");
        std::fs::create_dir_all(&good_w).unwrap();
        std::fs::write(
            good_w.join("widget.json"),
            r#"{"id":"good-card","name":"Good Card","version":"1.0.0","license":"MIT","default_size":{"w":200,"h":120},"min_size":{"w":100,"h":60}}"#,
        )
        .unwrap();
        std::fs::write(
            good_w.join("widget.html"),
            r#"<div style="width:100%;height:100%;background:#111;color:#fff;display:flex;align-items:center;justify-content:center;">{{ cpu.temp.value | default(0) | int }}℃</div>"#,
        )
        .unwrap();
        std::fs::write(good_w.join("style.css"), "").unwrap();

        let good_d = ddir.join("good-dash");
        std::fs::create_dir_all(&good_d).unwrap();
        std::fs::write(
            good_d.join("design.json"),
            r##"{"id":"good-dash","name":"Good Dash","version":"1.0.0","license":"MIT","targets":[{"aspect":"square"}],"background_color":"#050a18","widgets":[{"x":0.1,"y":0.1,"w":0.8,"h":0.8,"kind":{"type":"html","widget":"good-card","version":"1.0.0","params":{}}}]}"##,
        )
        .unwrap();

        let previews = validate_packages(Some(&wdir), Some(&ddir)).unwrap();
        assert!(previews.contains_key(&(PackageKind::Widget, "good-card".into())));
        assert!(previews.contains_key(&(PackageKind::Design, "good-dash".into())));

        // Bad fixture 1: missing license + executable file + oversized preview.png (> 1 MB).
        let bad1 = tmp.path().join("bad-no-license");
        std::fs::create_dir_all(&bad1).unwrap();
        std::fs::write(
            bad1.join("widget.json"),
            r#"{"id":"bad-no-license","name":"Bad","version":"1.0.0","default_size":{"w":200,"h":120}}"#,
        )
        .unwrap();
        std::fs::write(bad1.join("widget.html"), "<div>hi</div>").unwrap();
        assert!(validate_widget_dir(&bad1).is_err());

        let bad_exe = tmp.path().join("bad-exe");
        std::fs::create_dir_all(&bad_exe).unwrap();
        std::fs::write(
            bad_exe.join("widget.json"),
            r#"{"id":"bad-exe","name":"Bad Exe","version":"1.0.0","license":"MIT","default_size":{"w":200,"h":120}}"#,
        )
        .unwrap();
        std::fs::write(bad_exe.join("widget.html"), "<div>hi</div>").unwrap();
        std::fs::write(bad_exe.join("payload.exe"), b"MZ").unwrap();
        assert!(validate_widget_dir(&bad_exe).is_err());

        let bad_preview = tmp.path().join("bad-preview");
        std::fs::create_dir_all(&bad_preview).unwrap();
        std::fs::write(
            bad_preview.join("widget.json"),
            r#"{"id":"bad-preview","name":"Bad Preview","version":"1.0.0","license":"MIT","default_size":{"w":200,"h":120}}"#,
        )
        .unwrap();
        std::fs::write(bad_preview.join("widget.html"), "<div>hi</div>").unwrap();
        std::fs::write(
            bad_preview.join("preview.png"),
            vec![0u8; MAX_PREVIEW_PNG_BYTES + 1],
        )
        .unwrap();
        assert!(validate_widget_dir(&bad_preview).is_err());

        // Bad fixture 2: broken template syntax + design referencing missing widget.
        let bad2 = tmp.path().join("bad-template");
        std::fs::create_dir_all(&bad2).unwrap();
        std::fs::write(
            bad2.join("widget.json"),
            r#"{"id":"bad-template","name":"Broken","version":"1.0.0","license":"MIT","default_size":{"w":200,"h":120}}"#,
        )
        .unwrap();
        std::fs::write(bad2.join("widget.html"), "<div>{{ broken( </div>").unwrap();
        assert!(validate_widget_dir(&bad2).is_err());

        let bad_design = tmp.path().join("bad-design");
        std::fs::create_dir_all(&bad_design).unwrap();
        std::fs::write(
            bad_design.join("design.json"),
            r##"{"id":"bad-design","name":"Bad Design","version":"1.0.0","license":"MIT","targets":[{"aspect":"square"}],"background_color":"#050a18","widgets":[{"x":0,"y":0,"w":1,"h":1,"kind":{"type":"html","widget":"missing-widget"}}]}"##,
        )
        .unwrap();
        assert!(validate_design_dir(&bad_design, Some(&wdir)).is_err());
    }
}
