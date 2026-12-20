//! Renders the wide-dashboard widgets as full-frame transparent PNG overlays for the 8.8" panel
//! (480x1920, the panel's native orientation) and times the PNG encoder. Experiment tool:
//! `cargo run --release -p zerorgb-runtime --example overlay_png -- <out dir>`.
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ImageEncoder, Rgba, RgbaImage};
use std::time::Instant;
use zerorgb_core::sensor::SensorUnit as U;
use zerorgb_html::{HtmlRenderer, NowCtx, ScreenCtx, SensorInput, TemplateContext};

fn readings(t: f32) -> Vec<SensorInput> {
    let r = |k: &str, v: f32, u| SensorInput {
        key: k.into(),
        value: v,
        unit: u,
        label: k.into(),
    };
    vec![
        r("system:cpu.temp", 45.0 + t, U::Celsius),
        r("system:cpu.load", 20.0 + t * 3.0, U::Percent),
        r("system:ram.load", 40.0 + t, U::Percent),
        r("gpu0:temp", 50.0 + t, U::Celsius),
        r("gpu0:load", 30.0 + t * 4.0, U::Percent),
        r("gpu0:power", 100.0 + t * 8.0, U::Watts),
        r("gpu0:fan", 1500.0 + t * 40.0, U::Rpm),
    ]
}

fn encode(img: &RgbaImage, c: CompressionType, f: FilterType) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, c, f)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    out
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let design: serde_json::Value =
        serde_json::from_str(include_str!("../../../designs/wide-dashboard/design.json")).unwrap();
    let (w, h) = (1920.0f32, 480.0f32);
    let mut renderers = Vec::new();
    for wd in design["widgets"].as_array().unwrap() {
        let kind = &wd["kind"];
        if kind["type"] != "html" {
            continue;
        }
        let g = |k: &str| wd[k].as_f64().unwrap() as f32;
        let (x, y, ww, hh) = (g("x") * w, g("y") * h, g("w") * w, g("h") * h);
        let pkg = zerorgb_runtime::load_widget_pkg(kind["widget"].as_str().unwrap()).unwrap();
        let params = kind["params"].as_object().cloned().unwrap_or_default();
        let merged = pkg.manifest.merged_params(&params);
        let screen = ScreenCtx {
            width: ww as u32,
            height: hh as u32,
            round: false,
        };
        renderers.push((
            x as i64,
            y as i64,
            HtmlRenderer::new(pkg, screen.clone(), 15).unwrap(),
            screen,
            merged,
        ));
    }
    let mut sizes = Vec::new();
    for variant in 0..8u32 {
        let mut upright = RgbaImage::new(1920, 480);
        for (x, y, hr, screen, merged) in &mut renderers {
            let ctx = TemplateContext::build(
                screen.clone(),
                NowCtx::from_local(),
                &readings(variant as f32),
                merged.clone(),
            );
            let img = hr.render_rgba(&ctx, 0).unwrap();
            image::imageops::overlay(&mut upright, &img, *x, *y);
        }
        // A bright bar that moves with the variant, so a shown (or missed) update is visible.
        let bx = 40 + variant * 220;
        for yy in 440..470 {
            for xx in bx..(bx + 160).min(1920) {
                upright.put_pixel(xx, yy, Rgba([255, 80, 0, 255]));
            }
        }
        // Panel native orientation: turned 90 degrees like the JPEG frames (rotation offset 90).
        let native = image::imageops::rotate90(&upright);
        let t = Instant::now();
        let png = encode(&native, CompressionType::Fast, FilterType::Sub);
        let fast = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let default = encode(&native, CompressionType::Default, FilterType::Adaptive);
        let dflt = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let none_filter = encode(&native, CompressionType::Fast, FilterType::NoFilter);
        let nofilter = t.elapsed().as_secs_f64() * 1000.0;
        std::fs::write(out.join(format!("ov-{variant}.png")), &png).unwrap();
        sizes.push((
            png.len(),
            fast,
            default.len(),
            dflt,
            none_filter.len(),
            nofilter,
        ));
    }
    std::fs::write(
        out.join("clear.png"),
        encode(
            &RgbaImage::new(480, 1920),
            CompressionType::Best,
            FilterType::Adaptive,
        ),
    )
    .unwrap();
    for (i, (fs, ft, ds, dt, ns, nt)) in sizes.iter().enumerate() {
        println!("variant {i}: fast+sub {} KiB {ft:.1} ms | default+adaptive {} KiB {dt:.1} ms | fast+nofilter {} KiB {nt:.1} ms", fs / 1024, ds / 1024, ns / 1024);
    }
}
