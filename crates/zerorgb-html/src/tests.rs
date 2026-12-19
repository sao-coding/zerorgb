//! Unit tests for `zerorgb-html`.

use crate::context::{NowCtx, ScreenCtx, SensorInput, TemplateContext};
use crate::examples::load_example_theme;
use crate::renderer::{analyze_css_animations, AnimationPlan, HtmlRenderer};
use crate::theme::{
    import_theme_zip, validate_asset_url, validate_relative_path, ThemeManifest, ThemePackage,
};
use chrono::NaiveDateTime;
use std::io::Write;
use std::time::Instant;
use zerorgb_core::display::{DisplayInfo, DisplayShape, ImageFormat};
use zerorgb_core::sensor::SensorUnit;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn sample_now(sec: u32) -> NowCtx {
    let dt =
        NaiveDateTime::parse_from_str(&format!("2026-12-19 14:35:{sec:02}"), "%Y-%m-%d %H:%M:%S")
            .unwrap();
    NowCtx::from_naive(dt)
}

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

fn inline_theme(html: &str, css: &str) -> ThemePackage {
    ThemePackage {
        manifest: ThemeManifest {
            id: "test-theme".into(),
            name: "Test".into(),
            author: String::new(),
            version: "1.0.0".into(),
            fps: None,
            targets: Vec::new(),
            params: Vec::new(),
        },
        html: html.to_owned(),
        css: css.to_owned(),
        dir: None,
    }
}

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
    }
}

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
    assert!(ctx.fans.is_empty());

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

#[test]
fn cache_key_ignores_seconds_when_template_does_not_use_seconds() {
    let theme = inline_theme(
        "<div>{{ now.hour }}:{{ now.minute }} {{ cpu.temp.value | fixed(0) }}</div>",
        "",
    );
    let screen = ScreenCtx {
        width: 200,
        height: 100,
        round: false,
    };
    let renderer = HtmlRenderer::new(theme, screen.clone(), 20).unwrap();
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
        w.start_file("theme.html", opts).unwrap();
        w.write_all(b"<div>hi</div>").unwrap();
        w.start_file("theme.json", opts).unwrap();
        w.write_all(br#"{"id":"bad","name":"Bad"}"#).unwrap();
        w.start_file("assets/evil.exe", opts).unwrap();
        w.write_all(b"MZ").unwrap();
        w.finish().unwrap();
    }
    assert!(import_theme_zip(&bad_exe_zip, &dir.join("out")).is_err());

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
    assert!(import_theme_zip(&bad_trav_zip, &dir.join("out")).is_err());

    // 3. Valid zip should succeed
    let good_zip = dir.join("good.zip");
    {
        let f = std::fs::File::create(&good_zip).unwrap();
        let mut w = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        w.start_file("theme.html", opts).unwrap();
        w.write_all(b"<div>{{ cpu.temp.value | default('--') }}</div>")
            .unwrap();
        w.start_file("theme.json", opts).unwrap();
        w.write_all(br#"{"id":"good-theme","name":"Good"}"#)
            .unwrap();
        w.finish().unwrap();
    }
    let manifest = import_theme_zip(&good_zip, &dir.join("out")).unwrap();
    assert_eq!(manifest.id, "good-theme");
    assert!(dir.join("out/good-theme/theme.html").is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fuel_limit_stops_runaway_loop() {
    let theme = inline_theme("{% for i in range(100000) %}x{% endfor %}", "");
    let screen = ScreenCtx {
        width: 100,
        height: 100,
        round: false,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(0), &[], serde_json::Map::new());
    let mut renderer = HtmlRenderer::new(theme, screen, 20).unwrap();
    let res = renderer.render_rgba(&ctx, 0);
    assert!(res.is_err());
}

#[test]
fn sample_render_and_cjk_celsius_produce_non_empty_pixels() {
    let theme = inline_theme(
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
    let mut renderer = HtmlRenderer::new(theme, screen, 20).unwrap();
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

#[test]
fn css_keyframes_animations_and_cycle_detection() {
    let css = r#"
        @keyframes pulse { 0% { opacity: 0.2; } 50% { opacity: 1.0; } 100% { opacity: 0.2; } }
        @keyframes spin { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
        .a { animation: pulse 2s linear infinite; }
        .b { animation: spin 3s linear infinite; }
    "#;
    assert_eq!(
        analyze_css_animations(&[css]),
        AnimationPlan::Periodic { cycle_ms: 6000 }
    );

    // Test actual pixel difference at t=0 vs t=500ms for transform, opacity, background-color
    let theme = inline_theme(
        r#"<div style="width:100px;height:100px;background:#000;display:flex;align-items:center;justify-content:center;"><div class="box"></div></div>"#,
        r#"
        @keyframes move {
            from { opacity: 0.1; transform: translateX(-20px); background-color: rgb(255, 0, 0); }
            to   { opacity: 1.0; transform: translateX(20px);  background-color: rgb(0, 255, 0); }
        }
        .box { width: 30px; height: 30px; animation: move 1000ms linear infinite; }
        "#,
    );
    let screen = ScreenCtx {
        width: 100,
        height: 100,
        round: false,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(0), &[], serde_json::Map::new());
    let mut renderer = HtmlRenderer::new(theme, screen, 20).unwrap();
    let f0 = renderer.render_rgba(&ctx, 0).unwrap();
    let f500 = renderer.render_rgba(&ctx, 500).unwrap();
    assert_ne!(
        f0.as_raw(),
        f500.as_raw(),
        "keyframe animation should change pixels over time"
    );

    // Test background-position and conic-gradient via @property
    let bg_theme = inline_theme(
        r#"<div style="width:100px;height:100px;" class="grad"></div>"#,
        r#"
        @property --angle { syntax: '<angle>'; inherits: false; initial-value: 0deg; }
        @keyframes sweep { from { --angle: 0deg; background-position: 0px 0px; } to { --angle: 180deg; background-position: 50px 0px; } }
        .grad { background: conic-gradient(from var(--angle), #ff0000, #0000ff); animation: sweep 1000ms linear infinite; }
        "#,
    );
    let mut bg_renderer = HtmlRenderer::new(
        bg_theme,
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

/// Renders the three example themes + animated frames to PNG/GIF in `scratch/` and prints timing stats.
/// Run with: `cargo test -p zerorgb-html render_checkpoint_a_examples -- --ignored --nocapture`
#[test]
#[ignore]
fn render_checkpoint_a_examples() {
    let out_dir = std::path::PathBuf::from(
        r"C:\Users\only\AppData\Roaming\orca\agy-sessions\cdd5d41310ca4e9ba88c6468b5ce5f87\brain\54b6c6b0-ea7e-4629-bc84-228e618d46af\scratch\checkpoint_a",
    );
    std::fs::create_dir_all(&out_dir).unwrap();

    let cases = [
        ("wide-dashboard", 1920u32, 480u32, false),
        ("square-stats", 320u32, 320u32, false),
        ("round-ring", 400u32, 400u32, true),
    ];

    for (id, w, h, round) in cases {
        let theme = load_example_theme(id).unwrap();
        let params = theme.manifest.default_params_map();
        let screen = ScreenCtx {
            width: w,
            height: h,
            round,
        };
        let ctx =
            TemplateContext::build(screen.clone(), sample_now(42), &sample_readings(), params);
        let mut renderer = HtmlRenderer::new(theme, screen, 30).unwrap();

        let iters = 5;
        let t0 = Instant::now();
        let mut last_img = None;
        for i in 0..iters {
            last_img = Some(renderer.render_rgba(&ctx, i as u64 * 100).unwrap());
        }
        let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;
        println!(
            "{id} ({w}x{h}, round={round}): avg render = {avg_ms:.2} ms/frame, plan = {:?}",
            renderer.animation_plan()
        );

        let png_path = out_dir.join(format!("{id}.png"));
        last_img.unwrap().save(&png_path).unwrap();
        println!("  saved {}", png_path.display());

        let info = test_display_info(w, h, round);
        let enc = renderer.frame(&ctx, &info, 0, 0).unwrap();
        println!("  encoded JPEG bytes = {}", enc.data.len());
    }

    // Render animated round-ring as a short GIF (16 frames across 8s cycle)
    let theme = load_example_theme("round-ring").unwrap();
    let params = theme.manifest.default_params_map();
    let screen = ScreenCtx {
        width: 400,
        height: 400,
        round: true,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(42), &sample_readings(), params);
    let mut renderer = HtmlRenderer::new(theme, screen, 15).unwrap();
    let gif_path = out_dir.join("round-ring-anim.gif");
    let gif_file = std::fs::File::create(&gif_path).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(gif_file, 10);
    encoder
        .set_repeat(image::codecs::gif::Repeat::Infinite)
        .unwrap();
    for i in 0..16 {
        let t_ms = i * 500;
        let rgba = renderer.render_rgba(&ctx, t_ms).unwrap();
        let frame = image::Frame::from_parts(rgba, 0, 0, image::Delay::from_numer_denom_ms(100, 1));
        encoder.encode_frame(frame).unwrap();
    }
    println!("  saved animated GIF {}", gif_path.display());
}

/// Bounding box center of "ink" (bright pixels) of an RGBA frame.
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

#[test]
fn round_example_is_centered_at_all_animation_times() {
    let theme = load_example_theme("round-ring").unwrap();
    let screen = ScreenCtx {
        width: 400,
        height: 400,
        round: true,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(5), &sample_readings(), {
        let mut m = serde_json::Map::new();
        m.insert("sensor1".into(), "system:cpu.load".into());
        m
    });
    let mut r = HtmlRenderer::new(theme, screen, 20).unwrap();
    let out = std::env::var("DUMP_DIR").unwrap_or_else(|_| ".".into());
    for t in [0u64, 1000, 2000, 3000, 4000] {
        let img = r.render_rgba(&ctx, t).unwrap();
        if std::env::var_os("DUMP_DIR").is_some() {
            img.save(format!("{out}/round-ring-{t}.png")).unwrap();
        }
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
fn full_ring_readings() -> Vec<SensorInput> {
    sample_readings()
        .into_iter()
        .map(|mut r| {
            if r.key.ends_with(".temp") || r.key.ends_with(":temp") || r.key.ends_with(".load") {
                r.value = 100.0;
            }
            r
        })
        .collect()
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn near(p: &image::Rgb<u8>, c: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= tol)
}

/// Decodes the JPEG a plugin would send and undoes the host rotation, giving the upright image.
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

/// Counts pixels of the unfilled track colour (#1e293b) inside a box.
fn track_pixels(img: &image::RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if near(img.get_pixel(x, y), [0x1e, 0x29, 0x3b], 8) {
                n += 1;
            }
        }
    }
    n
}

/// Bounding box `(x0, y0, x1, y1)` (inclusive) of pixels matching `c` inside a box.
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

fn encode_final(
    id: &str,
    upright: (u32, u32),
    info: &DisplayInfo,
    round: bool,
) -> zerorgb_core::display::EncodedImage {
    let theme = load_example_theme(id).unwrap();
    let mut params = theme.manifest.default_params_map();
    params.insert("sensor1".into(), "system:cpu.load".into());
    let screen = ScreenCtx {
        width: upright.0,
        height: upright.1,
        round,
    };
    let ctx = TemplateContext::build(screen.clone(), sample_now(5), &full_ring_readings(), params);
    let mut r = HtmlRenderer::new(theme, screen, 30).unwrap();
    let enc = r.frame(&ctx, info, 0, 0).unwrap();
    (*enc).clone()
}

/// TL V2 LCD (lianli-wireless lcd.luau: 400x400, JPEG, no rotation): the round-ring design
/// must be centered and its arc must sit on its track.
#[test]
fn tl_v2_final_jpeg_is_centered_and_circular() {
    let info = test_display_info(400, 400, true);
    let enc = encode_final("round-ring", (400, 400), &info, true);
    let img = decode_upright(&enc, 0);

    // Full ring: no unfilled track may show (the arc is concentric with the track).
    let n = track_pixels_in_annulus(&img, 200.0, 200.0, 140.0, 168.0);
    assert!(
        n < 60,
        "arc is offset from its track: {n} track pixels visible"
    );

    // Outer edge of the arc stroke along the two axes, found by growing from a seed inside the
    // stroke (r = 154 +- 12 around the center) so the dashed orbit ring does not interfere.
    let cyan = |x: u32, y: u32| near(img.get_pixel(x, y), [0x00, 0xe5, 0xff], 40);
    let grow = |sx: i32, sy: i32, dx: i32, dy: i32| {
        assert!(cyan(sx as u32, sy as u32), "no arc at seed ({sx}, {sy})");
        let (mut x, mut y) = (sx, sy);
        while cyan((x + dx) as u32, (y + dy) as u32) {
            x += dx;
            y += dy;
        }
        (x, y)
    };
    let (_, top) = grow(200, 46, 0, -1);
    let (_, bottom) = grow(200, 354, 0, 1);
    let (left, _) = grow(46, 200, -1, 0);
    let (right, _) = grow(354, 200, 1, 0);
    let (w, h) = (right - left + 1, bottom - top + 1);
    assert!((w - h).abs() <= 2, "not a circle: {w}x{h}");
    let (cx, cy) = (
        f64::from(left + right + 1) / 2.0,
        f64::from(top + bottom + 1) / 2.0,
    );
    assert!(
        (cx - 200.0).abs() <= 2.0 && (cy - 200.0).abs() <= 2.0,
        "center ({cx}, {cy})"
    );
}

/// Universal Screen 8.8" (lianli-universal-screen main.luau: native 480x1920 JPEG, the host
/// rotates the upright 1920x480 design by 90 degrees): both gauges of wide-dashboard must be
/// circles whose arc sits on the track, in the final bytes.
#[test]
fn universal_screen_final_jpeg_rings_are_circles() {
    let mut info = test_display_info(480, 1920, false);
    info.rotation_offset = 90;
    let enc = encode_final("wide-dashboard", (1920, 480), &info, false);
    assert_eq!((enc.width, enc.height), (480, 1920));
    let img = decode_upright(&enc, 90);
    assert_eq!(img.dimensions(), (1920, 480));

    // (search box around each ring, arc colour); the boxes lie inside the metric panels.
    for (name, (bx0, bx1), arc) in [
        ("cpu", (700u32, 960u32), [0x00u8, 0xe5, 0xff]),
        ("gpu", (1140, 1400), [0xa8, 0x55, 0xf7]),
    ] {
        let area = (bx0, 100, bx1, 345);
        let n = track_pixels(&img, area.0, area.1, area.2, area.3);
        assert!(
            n < 120,
            "{name}: arc is offset from its track: {n} track pixels visible"
        );
        let (x0, y0, x1, y1) = color_bbox(&img, area, arc);
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        assert!(w.abs_diff(h) <= 2, "{name}: not a circle: {w}x{h}");
    }
}

/// Track-coloured pixels inside the annulus `r_in..r_out` around `(cx, cy)`.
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
