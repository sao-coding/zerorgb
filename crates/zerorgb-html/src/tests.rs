//! Unit tests for `zerorgb-html`.

#[cfg(feature = "engine")]
use crate::context::{NowCtx, ScreenCtx, SensorInput, TemplateContext};
use crate::examples::load_example_widget;
use crate::protocol::{
    read_frame, write_frame, RendererRequest, RendererResponse, PROTOCOL_VERSION,
};
#[cfg(feature = "engine")]
use crate::renderer::{analyze_css_animations, AnimationPlan, HtmlRenderer};
use crate::widget::{import_widget_zip, validate_asset_url, validate_relative_path};
#[cfg(feature = "engine")]
use crate::widget::{WidgetManifest, WidgetPackage};
#[cfg(feature = "engine")]
use chrono::NaiveDateTime;
use std::io::Write;
#[cfg(feature = "engine")]
use zerorgb_core::display::{DisplayInfo, DisplayShape, ImageFormat};
#[cfg(feature = "engine")]
use zerorgb_core::sensor::SensorUnit;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[cfg(feature = "engine")]
fn sample_now(sec: u32) -> NowCtx {
    let dt =
        NaiveDateTime::parse_from_str(&format!("2026-12-19 14:35:{sec:02}"), "%Y-%m-%d %H:%M:%S")
            .unwrap();
    NowCtx::from_naive(dt)
}

#[cfg(feature = "engine")]
fn sample_readings() -> Vec<SensorInput> {
    vec![
        SensorInput {
            key: "system:cpu.temp".into(),
            value: 54.2,
            unit: SensorUnit::Celsius,
            label: "CPU Temp".into(),
        },
        SensorInput {
            key: "system:cpu.load".into(),
            value: 32.5,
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
            value: 61.8,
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
        SensorInput {
            key: "system:ram.used_mb".into(),
            value: 16384.0,
            unit: SensorUnit::Megabytes,
            label: "RAM Used".into(),
        },
        SensorInput {
            key: "mobo:fan1.rpm".into(),
            value: 1240.0,
            unit: SensorUnit::Rpm,
            label: "Chassis Fan".into(),
        },
    ]
}

#[cfg(feature = "engine")]
fn inline_widget(html: &str, css: &str) -> WidgetPackage {
    WidgetPackage {
        manifest: WidgetManifest {
            id: "test-widget".into(),
            name: "Test".into(),
            author: String::new(),
            version: "1.0.0".into(),
            fps: None,
            license: String::new(),
            default_size: Default::default(),
            min_size: None,
            aspect: None,
            tags: Vec::new(),
            min_app_version: None,
            params: Vec::new(),
        },
        html: html.to_owned(),
        css: css.to_owned(),
        dir: None,
    }
}

#[cfg(feature = "engine")]
fn test_display_info(w: u32, h: u32, round: bool) -> DisplayInfo {
    DisplayInfo {
        id: "lcd".into(),
        name: "LCD".into(),
        width: w,
        height: h,
        shape: if round {
            DisplayShape::Circle
        } else {
            DisplayShape::Rect
        },
        format: ImageFormat::Jpeg,
        max_fps: 30,
        max_bytes: None,
        has_brightness: false,
        keepalive_ms: None,
        rotation_offset: 0,
        layers: None,
    }
}

#[cfg(feature = "engine")]
#[test]
fn context_missing_sensors_never_show_undefined() {
    let ctx = TemplateContext::build(
        ScreenCtx {
            width: 200,
            height: 100,
            round: false,
        },
        sample_now(10),
        &[],
        serde_json::Map::new(),
    );
    assert!(ctx.cpu.temp.is_none());
    assert!(ctx.gpu.temp.is_none());
    assert_eq!(ctx.fans.len(), 0);

    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(minijinja::UndefinedBehavior::Chainable);
    crate::context::register_helpers(&mut env);
    env.add_template(
        "t",
        "{% if cpu.temp %}YES{% else %}NO{% endif %}|{{ cpu.temp.value | default('--') }}|{{ cpu.temp }}",
    )
    .unwrap();
    let out = env
        .get_template("t")
        .unwrap()
        .render(minijinja::value::Serde(&ctx))
        .unwrap();
    assert_eq!(out, "NO|--|");
    assert!(!out.contains("undefined"));
}

#[cfg(feature = "engine")]
#[test]
fn filters_and_ring_work() {
    let ctx = TemplateContext::build(
        ScreenCtx {
            width: 200,
            height: 100,
            round: false,
        },
        sample_now(42),
        &sample_readings(),
        serde_json::Map::new(),
    );

    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(minijinja::UndefinedBehavior::Chainable);
    crate::context::register_helpers(&mut env);
    env.add_template(
        "t",
        "{{ cpu.temp.value | fixed(1) }}|{{ cpu.temp.value | int }}|{{ cpu.load | pct | int }}|{{ 150 | clamp(0, 100) }}|{{ cpu.temp | unit }}|{{ now | strftime('%H:%M:%S') }}|{{ ring(0.5, 40, 8) }}",
    )
    .unwrap();
    let out = env
        .get_template("t")
        .unwrap()
        .render(minijinja::value::Serde(&ctx))
        .unwrap();
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!(parts[0], "54.2");
    assert_eq!(parts[1], "54");
    assert_eq!(parts[2], "32");
    assert_eq!(parts[3], "100.0");
    assert_eq!(parts[4], "54.2℃");
    assert_eq!(parts[5], "14:35:42");
    assert!(parts[6].starts_with("M 44.00 4.00 A 40.00 40.00"));
}

#[cfg(feature = "engine")]
#[test]
fn cache_key_ignores_seconds_when_template_does_not_use_seconds() {
    let widget = inline_widget(
        "<div>{{ now.hour }}:{{ now.minute }} {{ cpu.temp.value | fixed(0) }}</div>",
        "",
    );
    let screen = ScreenCtx {
        width: 200,
        height: 100,
        round: false,
    };
    let renderer = HtmlRenderer::new(widget, screen.clone(), 20).unwrap();
    assert!(renderer.uses_minute());
    assert!(!renderer.uses_second());

    let ctx1 = TemplateContext::build(
        screen.clone(),
        sample_now(10),
        &sample_readings(),
        serde_json::Map::new(),
    );
    let ctx2 = TemplateContext::build(
        screen.clone(),
        sample_now(55),
        &sample_readings(),
        serde_json::Map::new(),
    );
    assert_eq!(renderer.data_key(&ctx1), renderer.data_key(&ctx2));

    let dt_next_min =
        NaiveDateTime::parse_from_str("2026-12-19 14:36:10", "%Y-%m-%d %H:%M:%S").unwrap();
    let ctx3 = TemplateContext::build(
        screen,
        NowCtx::from_naive(dt_next_min),
        &sample_readings(),
        serde_json::Map::new(),
    );
    assert_ne!(renderer.data_key(&ctx1), renderer.data_key(&ctx3));
}

#[test]
fn path_traversal_and_urls_rejected() {
    assert!(validate_relative_path("../secret.png").is_err());
    assert!(validate_relative_path("assets/../../secret.png").is_err());
    assert!(validate_relative_path("/etc/passwd").is_err());
    assert!(validate_relative_path("C:\\Windows\\win.ini").is_err());
    assert!(validate_relative_path("http://example.com/a.png").is_err());
    assert!(validate_relative_path("https://example.com/a.png").is_err());
    assert!(validate_relative_path("file:///c:/a.png").is_err());
    assert!(validate_relative_path("assets/bg.png").is_ok());

    let huge_data = format!("data:image/png;base64,{}", "A".repeat(1_100_000));
    assert!(validate_asset_url(&huge_data).is_err());
    assert!(validate_asset_url("data:image/png;base64,AAAA").is_ok());
}

#[test]
fn zip_import_validation() {
    let dir = std::env::temp_dir().join("zerorgb_html_zip_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. Zip with .exe should be rejected
    let bad_exe_zip = dir.join("bad_exe.zip");
    {
        let f = std::fs::File::create(&bad_exe_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        w.start_file("widget.html", opts).unwrap();
        w.write_all(b"<div>hi</div>").unwrap();
        w.start_file("widget.json", opts).unwrap();
        w.write_all(br#"{"id":"bad","name":"Bad"}"#).unwrap();
        w.start_file("assets/evil.exe", opts).unwrap();
        w.write_all(b"MZ").unwrap();
        w.finish().unwrap();
    }
    assert!(import_widget_zip(&bad_exe_zip, &dir.join("out")).is_err());

    // 2. Zip with path traversal should be rejected
    let bad_trav_zip = dir.join("bad_trav.zip");
    {
        let f = std::fs::File::create(&bad_trav_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        w.start_file("../escape.txt", opts).unwrap();
        w.write_all(b"nope").unwrap();
        w.finish().unwrap();
    }
    assert!(import_widget_zip(&bad_trav_zip, &dir.join("out")).is_err());

    // 3. Valid zip should succeed
    let good_zip = dir.join("good.zip");
    {
        let f = std::fs::File::create(&good_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        w.start_file("widget.html", opts).unwrap();
        w.write_all(b"<div>{{ cpu.temp.value | default('--') }}</div>")
            .unwrap();
        w.start_file("widget.json", opts).unwrap();
        w.write_all(br#"{"id":"good-widget","name":"Good"}"#)
            .unwrap();
        w.finish().unwrap();
    }
    let manifest = import_widget_zip(&good_zip, &dir.join("out")).unwrap();
    assert_eq!(manifest.id, "good-widget");
    assert!(dir.join("out/good-widget/widget.html").is_file());

    // 4. export_widget_package roundtrip for built-in in-memory widget
    let ring = load_example_widget("ring").unwrap();
    let exported_ring = dir.join("ring.zip");
    crate::export_widget_package(&ring, &exported_ring).unwrap();
    let reimported = import_widget_zip(&exported_ring, &dir.join("out2")).unwrap();
    assert_eq!(reimported.id, "ring");
    assert!(dir.join("out2/ring/widget.html").is_file());

    // 5. import_design_zip normalizes SavedCanvasDesign and respects local widgets
    let design_zip = dir.join("bundle.zip");
    let saved_json = serde_json::json!({
        "id": "my-design",
        "name": "My Design",
        "width": 400,
        "height": 400,
        "round": true,
        "background_color": "#050a18",
        "layers": [
            { "id": "l1", "x": 0.0, "y": 0.0, "w": 400.0, "h": 400.0, "kind": { "type": "html", "widget": "ring", "params": {} } }
        ],
        "updated_at": 1
    });
    crate::export_design_bundle(&saved_json.to_string(), &[ring], &design_zip).unwrap();
    let res = crate::import_design_zip(
        &design_zip,
        &dir.join("designs"),
        &dir.join("widgets"),
        |wid| wid == "ring",
    )
    .unwrap();
    assert_eq!(res.id, "my-design");
    assert_eq!(res.skipped_local_widgets, vec!["ring"]);
    assert!(dir.join("designs/my-design/design.json").is_file());
    assert!(!dir.join("widgets/ring").exists());

    // 6. export_design_bundle_with_assets + import_design_zip bundles and extracts image assets
    let img_src = dir.join("pic.png");
    std::fs::write(&img_src, [0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]).unwrap();
    let img_zip = dir.join("with_image.zip");
    let design_with_img = serde_json::json!({
        "id": "img-design",
        "name": "Image Design",
        "width": 320,
        "height": 320,
        "round": false,
        "background_color": "#000000",
        "layers": [
            { "id": "i1", "x": 10.0, "y": 10.0, "w": 100.0, "h": 100.0, "kind": { "type": "image", "path": "assets/pic.png", "fit": "cover" } }
        ],
        "updated_at": 2
    });
    crate::export_design_bundle_with_assets(
        &design_with_img.to_string(),
        &[],
        &[("assets/pic.png".to_owned(), img_src)],
        &img_zip,
    )
    .unwrap();
    let img_res =
        crate::import_design_zip(&img_zip, &dir.join("designs"), &dir.join("widgets"), |_| {
            false
        })
        .unwrap();
    assert_eq!(img_res.id, "img-design");
    assert!(dir.join("designs/img-design/assets/pic.png").is_file());
    let imported_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("designs/img-design/design.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        imported_json["widgets"][0]["kind"]["path"].as_str(),
        Some("assets/pic.png")
    );

    // 7. Byte-based zip export/detect/import roundtrips match file-based helpers
    let ring = load_example_widget("ring").unwrap();
    let ring_bytes = crate::export_widget_package_bytes(&ring).unwrap();
    assert_eq!(
        crate::detect_zip_package_kind_bytes(&ring_bytes).unwrap(),
        crate::ZipPackageKind::Widget
    );
    let ring_m = crate::import_widget_zip_bytes(&ring_bytes, &dir.join("out_bytes")).unwrap();
    assert_eq!(ring_m.id, "ring");
    assert!(dir.join("out_bytes/ring/widget.html").is_file());

    let design_bytes = crate::export_design_bundle_bytes(&saved_json.to_string(), &[ring]).unwrap();
    assert_eq!(
        crate::detect_zip_package_kind_bytes(&design_bytes).unwrap(),
        crate::ZipPackageKind::Design
    );
    let d_res = crate::import_design_zip_bytes(
        &design_bytes,
        &dir.join("designs_bytes"),
        &dir.join("widgets_bytes"),
        |_| false,
    )
    .unwrap();
    assert_eq!(d_res.id, "my-design");
    assert_eq!(d_res.imported_widgets, vec!["ring"]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "engine")]
#[test]
fn fuel_limit_stops_runaway_loop() {
    let widget = inline_widget("{% for i in range(100000) %}x{% endfor %}", "");
    let screen = ScreenCtx {
        width: 100,
        height: 100,
        round: false,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(0), &[], serde_json::Map::new());
    let mut renderer = HtmlRenderer::new(widget, screen, 20).unwrap();
    let res = renderer.render_rgba(&ctx, 0);
    assert!(res.is_err());
}

#[cfg(feature = "engine")]
#[test]
fn sample_render_and_cjk_celsius_produce_non_empty_pixels() {
    let widget = inline_widget(
        r#"<div style="width:320px;height:120px;background:#0f172a;color:#ffffff;font-size:32px;display:flex;align-items:center;justify-content:center;font-family:'Segoe UI','Microsoft JhengHei',sans-serif;">CPU 溫度 {{ cpu.temp.value | fixed(1) }}℃</div>"#,
        "",
    );
    let screen = ScreenCtx {
        width: 320,
        height: 120,
        round: false,
    };
    let ctx = TemplateContext::build(
        screen.clone(),
        sample_now(0),
        &sample_readings(),
        serde_json::Map::new(),
    );
    let mut renderer = HtmlRenderer::new(widget, screen, 20).unwrap();
    let img = renderer.render_rgba(&ctx, 0).unwrap();
    assert_eq!(img.dimensions(), (320, 120));

    // Verify we have both background pixels and bright white text pixels
    let bright_pixels = img
        .pixels()
        .filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200)
        .count();
    assert!(
        bright_pixels > 100,
        "expected rendered CJK + ℃ text pixels, got {bright_pixels}"
    );
}

#[cfg(feature = "engine")]
#[test]
fn css_keyframes_animations_and_cycle_detection() {
    let css = r"
        @keyframes pulse { 0% { opacity: 0.2; } 50% { opacity: 1.0; } 100% { opacity: 0.2; } }
        @keyframes spin { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
        .a { animation: pulse 2s linear infinite; }
        .b { animation: spin 3s linear infinite; }
    ";
    assert_eq!(
        analyze_css_animations(&[css]),
        AnimationPlan::Periodic { cycle_ms: 6000 }
    );

    // Test actual pixel difference at t=0 vs t=500ms for transform, opacity, background-color
    let widget = inline_widget(
        r#"<div style="width:100px;height:100px;background:#000;display:flex;align-items:center;justify-content:center;"><div class="box"></div></div>"#,
        r"
        @keyframes move {
            from { opacity: 0.1; transform: translateX(-20px); background-color: rgb(255, 0, 0); }
            to   { opacity: 1.0; transform: translateX(20px);  background-color: rgb(0, 255, 0); }
        }
        .box { width: 30px; height: 30px; animation: move 1000ms linear infinite; }
        ",
    );
    let screen = ScreenCtx {
        width: 100,
        height: 100,
        round: false,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(0), &[], serde_json::Map::new());
    let mut renderer = HtmlRenderer::new(widget, screen, 20).unwrap();
    let f0 = renderer.render_rgba(&ctx, 0).unwrap();
    let f500 = renderer.render_rgba(&ctx, 500).unwrap();
    assert_ne!(
        f0.as_raw(),
        f500.as_raw(),
        "keyframe animation should change pixels over time"
    );

    // Test background-position and conic-gradient via @property
    let bg_widget = inline_widget(
        r#"<div style="width:100px;height:100px;" class="grad"></div>"#,
        r"
        @property --angle { syntax: '<angle>'; inherits: false; initial-value: 0deg; }
        @keyframes sweep { from { --angle: 0deg; background-position: 0px 0px; } to { --angle: 180deg; background-position: 50px 0px; } }
        .grad { background: conic-gradient(from var(--angle), #ff0000, #0000ff); animation: sweep 1000ms linear infinite; }
        ",
    );
    let mut bg_renderer = HtmlRenderer::new(
        bg_widget,
        ScreenCtx {
            width: 100,
            height: 100,
            round: false,
        },
        20,
    )
    .unwrap();
    let g0 = bg_renderer.render_rgba(&ctx, 0).unwrap();
    let g500 = bg_renderer.render_rgba(&ctx, 500).unwrap();
    assert_ne!(
        g0.as_raw(),
        g500.as_raw(),
        "conic-gradient + @property angle should animate"
    );
}

/// Renders the example widgets at several sizes to PNG files in `DUMP_DIR`.
/// Run with: `DUMP_DIR=... cargo test -p zerorgb-html dump_example_widgets -- --ignored --nocapture`
#[cfg(feature = "engine")]
#[test]
#[ignore = "writes PNGs; set DUMP_DIR"]
fn dump_example_widgets() {
    let out = std::path::PathBuf::from(std::env::var("DUMP_DIR").expect("DUMP_DIR"));
    std::fs::create_dir_all(&out).unwrap();
    for (id, sizes) in [
        (
            "ring",
            vec![(400u32, 400u32), (200, 200), (120, 120), (480, 300)],
        ),
        (
            "stat-card",
            vec![(280, 150), (400, 160), (160, 90), (300, 300)],
        ),
        (
            "cpu-gpu-card",
            vec![(320, 400), (370, 440), (200, 240), (300, 200)],
        ),
    ] {
        for (w, h) in sizes {
            let widget = load_example_widget(id).unwrap();
            let params = widget.manifest.default_params_map();
            let screen = ScreenCtx {
                width: w,
                height: h,
                round: false,
            };
            let ctx =
                TemplateContext::build(screen.clone(), sample_now(42), &sample_readings(), params);
            let mut r = HtmlRenderer::new(widget, screen, 30).unwrap();
            let img = r.render_rgba(&ctx, 0).unwrap();
            img.save(out.join(format!("{id}-{w}x{h}.png"))).unwrap();
        }
    }
}

/// Every example widget renders at its default and minimum size and a few odd shapes, draws
/// something, and never fails.
#[cfg(feature = "engine")]
#[test]
fn example_widgets_render_at_any_size() {
    for def in crate::examples::example_widgets() {
        let widget = load_example_widget(def.id).unwrap();
        let m = widget.manifest.clone();
        let mut sizes = vec![(m.default_size.w, m.default_size.h)];
        if let Some(min) = m.min_size {
            sizes.push((min.w, min.h));
        }
        sizes.extend([(500, 200), (200, 500), (97, 83)]);
        for (w, h) in sizes {
            let screen = ScreenCtx {
                width: w,
                height: h,
                round: false,
            };
            let ctx = TemplateContext::build(
                screen.clone(),
                sample_now(42),
                &sample_readings(),
                m.default_params_map(),
            );
            let mut r = HtmlRenderer::new(widget.clone(), screen, 30)
                .unwrap_or_else(|e| panic!("{} {w}x{h}: {e}", def.id));
            let img = r
                .render_rgba(&ctx, 0)
                .unwrap_or_else(|e| panic!("{} {w}x{h}: {e}", def.id));
            assert_eq!(img.dimensions(), (w, h), "{} output size", def.id);
            assert!(
                img.pixels().any(|p| p[3] > 0 && (p[0] | p[1] | p[2]) > 40),
                "{} {w}x{h} drew nothing",
                def.id
            );
        }
    }
}

/// A stat card without a reading draws nothing instead of showing `--`.
#[cfg(feature = "engine")]
#[test]
fn stat_card_without_a_reading_is_empty() {
    let widget = load_example_widget("stat-card").unwrap();
    let mut params = widget.manifest.default_params_map();
    params.insert("sensor".into(), "system:cpu.power".into());
    let screen = ScreenCtx {
        width: 280,
        height: 150,
        round: false,
    };
    let readings: Vec<_> = sample_readings()
        .into_iter()
        .filter(|r| r.key != "system:cpu.power")
        .collect();
    let ctx = TemplateContext::build(screen.clone(), sample_now(1), &readings, params);
    let mut r = HtmlRenderer::new(widget, screen, 30).unwrap();
    let img = r.render_rgba(&ctx, 0).unwrap();
    assert!(
        img.pixels().all(|p| p[3] == 0),
        "expected a transparent frame"
    );
}

/// Bounding box center of "ink" (bright pixels) of an RGBA frame.
#[cfg(feature = "engine")]
fn ink_center(img: &image::RgbaImage, threshold: u8) -> Option<(f32, f32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for (x, y, p) in img.enumerate_pixels() {
        if p[0].max(p[1]).max(p[2]) > threshold {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    (x0 != u32::MAX).then(|| ((x0 + x1 + 1) as f32 / 2.0, (y0 + y1 + 1) as f32 / 2.0))
}

#[cfg(feature = "engine")]
#[test]
fn ring_widget_is_centered_at_all_animation_times() {
    let widget = load_example_widget("ring").unwrap();
    let screen = ScreenCtx {
        width: 400,
        height: 400,
        round: true,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(5), &sample_readings(), {
        let mut m = serde_json::Map::new();
        m.insert("sensor".into(), "system:cpu.load".into());
        m
    });
    let mut r = HtmlRenderer::new(widget, screen, 20).unwrap();
    for t in [0u64, 1000, 2000, 3000, 4000] {
        let img = r.render_rgba(&ctx, t).unwrap();
        let (cx, cy) = ink_center(&img, 50).unwrap();
        assert!(
            (cx - 200.0).abs() <= 2.0 && (cy - 200.0).abs() <= 2.0,
            "t={t}: ({cx}, {cy})"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Geometry of the final bytes: what an LCD plugin receives, decoded again.
// ---------------------------------------------------------------------------------------------

/// Readings that fill every ring completely (temperatures at their range maximum), so the
/// accent arc covers its track. Any track colour left visible then means that the arc is not
/// concentric with the track.
#[cfg(feature = "engine")]
fn full_ring_readings() -> Vec<SensorInput> {
    sample_readings()
        .into_iter()
        .map(|mut r| {
            if r.key
                .split(['.', ':'])
                .next_back()
                .is_some_and(|s| s == "temp" || s == "load")
            {
                r.value = 100.0;
            }
            r
        })
        .collect()
}

#[allow(clippy::trivially_copy_pass_by_ref)]
#[cfg(feature = "engine")]
fn near(p: &image::Rgb<u8>, c: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= tol)
}

/// Decodes the JPEG a plugin would send and undoes the host rotation, giving the upright image.
#[cfg(feature = "engine")]
fn decode_upright(
    enc: &zerorgb_core::display::EncodedImage,
    total_rotation: u16,
) -> image::RgbImage {
    assert_eq!(enc.format, ImageFormat::Jpeg);
    let img = image::load_from_memory_with_format(&enc.data, image::ImageFormat::Jpeg)
        .unwrap()
        .to_rgb8();
    assert_eq!(
        img.dimensions(),
        (enc.width, enc.height),
        "payload size = panel size"
    );
    match total_rotation {
        90 => image::imageops::rotate270(&img),
        180 => image::imageops::rotate180(&img),
        270 => image::imageops::rotate90(&img),
        _ => img,
    }
}

/// Bounding box `(x0, y0, x1, y1)` (inclusive) of pixels matching `c` inside a box.
#[cfg(feature = "engine")]
fn color_bbox(
    img: &image::RgbImage,
    (bx0, by0, bx1, by1): (u32, u32, u32, u32),
    c: [u8; 3],
) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in by0..by1 {
        for x in bx0..bx1 {
            if near(img.get_pixel(x, y), c, 40) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    assert!(
        x0 != u32::MAX,
        "no pixel of colour {c:?} in {bx0},{by0}..{bx1},{by1}"
    );
    (x0, y0, x1, y1)
}

#[cfg(feature = "engine")]
fn encode_final(
    id: &str,
    upright: (u32, u32),
    info: &DisplayInfo,
    round: bool,
) -> zerorgb_core::display::EncodedImage {
    let widget = load_example_widget(id).unwrap();
    let mut params = widget.manifest.default_params_map();
    params.insert("sensor".into(), "system:cpu.load".into());
    params.insert("orbit".into(), false.into());
    let screen = ScreenCtx {
        width: upright.0,
        height: upright.1,
        round,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(5), &full_ring_readings(), params);
    let mut r = HtmlRenderer::new(widget, screen, 30).unwrap();
    let enc = r.frame(&ctx, info, 0, 0).unwrap();
    (*enc).clone()
}

/// TL V2 LCD (lianli-wireless lcd.luau: 400x400, JPEG, no rotation): the ring widget filling
/// the screen must be centered and its arc must sit on its track.
#[cfg(feature = "engine")]
#[test]
fn tl_v2_final_jpeg_is_centered_and_circular() {
    let info = test_display_info(400, 400, true);
    let enc = encode_final("ring", (400, 400), &info, true);
    let img = decode_upright(&enc, 0);

    // The ring is drawn in a 360 unit box (r = 154, stroke 24) scaled to 400 px.
    let scale = 400.0 / 360.0;
    let mid = 154.0 * scale;
    let half = 12.0 * scale;
    let n = track_pixels_in_annulus(&img, 200.0, 200.0, mid - half + 4.0, mid + half - 4.0);
    assert!(
        n < 60,
        "arc is offset from its track: {n} track pixels visible"
    );

    let (x0, y0, x1, y1) = color_bbox(&img, (0, 0, 400, 400), [0x00, 0xe5, 0xff]);
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    assert!(w.abs_diff(h) <= 2, "not a circle: {w}x{h}");
    let (cx, cy) = (f64::from(x0 + x1 + 1) / 2.0, f64::from(y0 + y1 + 1) / 2.0);
    assert!(
        (cx - 200.0).abs() <= 2.0 && (cy - 200.0).abs() <= 2.0,
        "center ({cx}, {cy})"
    );
}

/// Track-coloured pixels inside the annulus `r_in..r_out` around `(cx, cy)`.
#[cfg(feature = "engine")]
fn track_pixels_in_annulus(
    img: &image::RgbImage,
    cx: f32,
    cy: f32,
    r_in: f32,
    r_out: f32,
) -> usize {
    let mut n = 0;
    for (x, y, p) in img.enumerate_pixels() {
        let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
        if d >= r_in && d <= r_out && near(p, [0x1e, 0x29, 0x3b], 8) {
            n += 1;
        }
    }
    n
}

#[test]
fn protocol_frame_roundtrip() {
    let mut buf = Vec::new();
    let req = RendererRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
    };
    write_frame(&mut buf, &req, b"pixels").unwrap();
    let mut cursor = std::io::Cursor::new(&buf);
    let (decoded, bin): (RendererRequest, Vec<u8>) = read_frame(&mut cursor).unwrap().unwrap();
    assert!(matches!(
        decoded,
        RendererRequest::Hello {
            protocol_version: PROTOCOL_VERSION
        }
    ));
    assert_eq!(bin, b"pixels");

    let resp = RendererResponse::HelloAck {
        protocol_version: PROTOCOL_VERSION,
        renderer_version: "0.2.0".into(),
    };
    let mut buf2 = Vec::new();
    write_frame(&mut buf2, &resp, &[]).unwrap();
    let mut cursor2 = std::io::Cursor::new(&buf2);
    let (decoded_resp, bin2): (RendererResponse, Vec<u8>) =
        read_frame(&mut cursor2).unwrap().unwrap();
    assert!(matches!(decoded_resp, RendererResponse::HelloAck { .. }));
    assert_eq!(bin2.len(), 0);
}

#[test]
fn widget_referenced_sensors_detects_params_and_gpu_power_without_comments() {
    use crate::widget::{ParamType, WidgetManifest, WidgetPackage, WidgetParam};
    use crate::widget_referenced_sensors;

    let stat = load_example_widget("stat-card").unwrap();
    assert_eq!(
        widget_referenced_sensors(&stat, &serde_json::Map::new()),
        vec!["system:ram.load".to_owned()]
    );

    let mut params = serde_json::Map::new();
    params.insert(
        "sensor".into(),
        serde_json::Value::String("gpu0:power".into()),
    );
    assert_eq!(
        widget_referenced_sensors(&stat, &params),
        vec!["gpu0:power".to_owned()]
    );

    let pkg = WidgetPackage {
        manifest: WidgetManifest {
            id: "custom".into(),
            name: "Custom".into(),
            author: String::new(),
            version: "1.0.0".into(),
            fps: None,
            license: String::new(),
            default_size: Default::default(),
            min_size: None,
            aspect: None,
            tags: vec![],
            min_app_version: None,
            params: vec![WidgetParam {
                key: "extra".into(),
                kind: ParamType::Sensor,
                default: serde_json::Value::String("system:cpu.temp".into()),
                label: Default::default(),
                min: None,
                max: None,
                step: None,
            }],
        },
        html: "<!-- {{ gpu.temp }} -->{# gpu.load #}<div>{{ gpu.power.value }} {{ sensors['gpu1:power'].value }}</div>".into(),
        css: String::new(),
        dir: None,
    };
    assert_eq!(
        widget_referenced_sensors(&pkg, &serde_json::Map::new()),
        vec![
            "gpu0:power".to_owned(),
            "gpu1:power".to_owned(),
            "system:cpu.temp".to_owned(),
        ]
    );
}
