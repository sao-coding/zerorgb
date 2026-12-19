//! Stage timings of the design render path, without hardware.
//!
//! `cargo run --release -p zerorgb-runtime --example perf_bench` prints, for the example designs on
//! their screen sizes: `draw` (compose + rotate, no encode), `encode` (JPEG), `all` (every widget
//! changed), `one` (one or two widgets changed, the usual sensor update), `html all` (every
//! HTML widget re-rendered once). `PERF_LAYERS=1` times each layer alone instead.
use std::time::Instant;
use zerorgb_core::display::{CanvasLayer, DisplayInfo, DisplayShape, ImageFormat};
use zerorgb_core::Rgb;
use zerorgb_display::{encode, CanvasKey, CanvasParams, CanvasRenderer, GaugeKey};
use zerorgb_html::{HtmlRenderer, NowCtx, ScreenCtx, SensorInput, TemplateContext};

fn info(w: u32, h: u32, round: bool, fps: u32) -> DisplayInfo {
    DisplayInfo {
        id: "bench".into(),
        name: "bench".into(),
        width: w,
        height: h,
        shape: if round {
            DisplayShape::Circle
        } else {
            DisplayShape::Rect
        },
        format: ImageFormat::Jpeg,
        max_fps: fps,
        max_bytes: None,
        has_brightness: false,
        keepalive_ms: None,
        rotation_offset: 0,
        layers: None,
    }
}

fn layers_of(design: &str, w: u32, h: u32) -> Vec<CanvasLayer> {
    let v: serde_json::Value = serde_json::from_str(design).unwrap();
    v["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, wd)| {
            let g = |k: &str| wd[k].as_f64().unwrap() as f32;
            let mut l: CanvasLayer = serde_json::from_value(serde_json::json!({
                "id": format!("w{i}"), "kind": wd["kind"],
                "x": g("x") * w as f32, "y": g("y") * h as f32,
                "w": g("w") * w as f32, "h": g("h") * h as f32,
            }))
            .unwrap();
            l.visible = true;
            l
        })
        .collect()
}

fn readings(t: f32) -> Vec<SensorInput> {
    let r = |k: &str, v: f32, u| SensorInput {
        key: k.into(),
        value: v,
        unit: u,
        label: k.into(),
    };
    use zerorgb_core::sensor::SensorUnit as U;
    vec![
        r("system:cpu.temp", 55.0 + t, U::Celsius),
        r("system:cpu.load", 30.0 + t, U::Percent),
        r("system:ram.load", 50.0 + t, U::Percent),
        r("gpu0:temp", 60.0 + t, U::Celsius),
        r("gpu0:load", 40.0 + t, U::Percent),
        r("gpu0:power", 120.0 + t, U::Watts),
        r("gpu0:fan", 1500.0 + t * 10.0, U::Rpm),
    ]
}

fn time<T>(n: usize, mut f: impl FnMut(usize) -> T) -> f64 {
    for i in 0..3 {
        std::hint::black_box(f(i));
    }
    let t = Instant::now();
    for i in 0..n {
        std::hint::black_box(f(i));
    }
    t.elapsed().as_secs_f64() * 1000.0 / n as f64
}

type Html = (
    usize,
    HtmlRenderer,
    ScreenCtx,
    serde_json::Map<String, serde_json::Value>,
);

/// Only slot `n % slots` moves between consecutive `n` (what a typical sensor update does).
fn one_key(slots: usize, n: usize) -> CanvasKey {
    CanvasKey::new(
        (0..slots)
            .map(|s| {
                let v = if s == n % slots.max(1) {
                    10.0 + (n % 80) as f32
                } else {
                    20.0 + s as f32
                };
                GaugeKey::from_reading_decimals(
                    Some((v, zerorgb_core::sensor::SensorUnit::Percent)),
                    0,
                )
            })
            .collect(),
    )
}

fn key_for(slots: usize, n: usize) -> CanvasKey {
    CanvasKey::new(
        (0..slots)
            .map(|s| {
                GaugeKey::from_reading_decimals(
                    Some((
                        10.0 + ((n * 7 + s) as f32 % 80.0),
                        zerorgb_core::sensor::SensorUnit::Percent,
                    )),
                    0,
                )
            })
            .collect(),
    )
    .with_clock(Some((n % 1400) as u16), None, None)
}

fn main() {
    let cases: [(&str, &str, u32, u32, bool, u32); 6] = [
        (
            "round-ring",
            include_str!("../../../designs/round-ring/design.json"),
            400,
            400,
            true,
            15,
        ),
        (
            "square-stats",
            include_str!("../../../designs/square-stats/design.json"),
            320,
            320,
            false,
            10,
        ),
        (
            "wide-dashboard",
            include_str!("../../../designs/wide-dashboard/design.json"),
            1920,
            480,
            false,
            30,
        ),
        (
            "gauge-ring",
            include_str!("../../../designs/gauge-ring/design.json"),
            400,
            400,
            true,
            15,
        ),
        (
            "gauge-minimal",
            include_str!("../../../designs/gauge-minimal/design.json"),
            320,
            320,
            false,
            10,
        ),
        (
            "panel-dashboard",
            include_str!("../../../designs/panel-dashboard/design.json"),
            1920,
            480,
            false,
            30,
        ),
    ];
    println!(
        "{:<16}{:>10}{:>10}{:>10}{:>10}{:>10}{:>10}{:>4}",
        "design", "size", "draw", "encode", "all", "one", "html all", "n"
    );
    if std::env::var("PERF_LAYERS").is_ok() {
        for (name, json, w, h, round, fps) in cases {
            per_layer(name, json, w, h, round, fps);
        }
        return;
    }
    for (name, json, w, h, round, fps) in cases {
        let mut info = info(w, h, round, fps);
        if w > h {
            // The wide screen is a 480x1920 panel mounted sideways.
            (info.width, info.height, info.rotation_offset) = (h, w, 90);
        }
        let layers = layers_of(json, w, h);
        let bg: Rgb = serde_json::from_value(serde_json::Value::String("#050a18".into())).unwrap();
        let params = CanvasParams::new(bg, layers.clone()).unwrap();
        let mut r = CanvasRenderer::new(&info, params.clone(), 0).unwrap();
        let slots = params.sensors().len();
        let mut hrs: Vec<Html> = Vec::new();
        for (idx, l) in layers.iter().enumerate() {
            if let zerorgb_core::display::CanvasLayerKind::Html { widget, params, .. } = &l.kind {
                let pkg = zerorgb_runtime::load_widget_pkg(widget).unwrap();
                let merged = pkg.manifest.merged_params(params);
                let screen = ScreenCtx {
                    width: l.w as u32,
                    height: l.h as u32,
                    round: false,
                };
                hrs.push((
                    idx,
                    HtmlRenderer::new(pkg, screen.clone(), fps).unwrap(),
                    screen,
                    merged,
                ));
            }
        }
        let html_n = hrs.len();
        for (idx, hr, screen, merged) in &mut hrs {
            let ctx = TemplateContext::build(
                screen.clone(),
                NowCtx::from_local(),
                &readings(0.0),
                merged.clone(),
            );
            let img = hr.render_rgba(&ctx, 0).unwrap();
            r.set_html_overlay(*idx, &img);
        }
        // canvas only (cache miss each frame): draw + convert + rotate + encode
        let frame = time(40, |i| r.frame_at(&key_for(slots, i + 1), 0).unwrap());
        let one = if slots > 0 {
            time(40, |i| r.frame_at(&one_key(slots, i + 1), 0).unwrap())
        } else {
            0.0
        };
        // the encoder alone on a realistic frame
        let jpg = r.frame_at(&key_for(slots, 0), 0).unwrap();
        std::fs::create_dir_all("target/perf").unwrap();
        std::fs::write(format!("target/perf/{name}.jpg"), &jpg.data).unwrap();
        let dec = image::load_from_memory(&jpg.data).unwrap().to_rgb8();
        let enc = time(40, |_| encode(&info, &dec).unwrap());
        // every html widget re-rendered and uploaded (what the engine does on any key change)
        let mut html_all = 0.0;

        if html_n > 0 {
            html_all = time(20, |i| {
                for (idx, hr, screen, merged) in &mut hrs {
                    let ctx = TemplateContext::build(
                        screen.clone(),
                        NowCtx::from_local(),
                        &readings(i as f32),
                        merged.clone(),
                    );
                    let img = hr.render_rgba(&ctx, 0).unwrap();
                    r.set_html_overlay(*idx, &img);
                }
            });
            let (idx, hr, screen, merged) = &mut hrs[0];
            let ctx = TemplateContext::build(
                screen.clone(),
                NowCtx::from_local(),
                &readings(0.0),
                merged.clone(),
            );
            let img = hr.render_rgba(&ctx, 0).unwrap();
            let _ov = time(40, |_| r.set_html_overlay(*idx, &img));
        }
        println!(
            "{:<16}{:>10}{:>9.2}m{:>9.2}m{:>9.2}m{:>9.2}m{:>9.2}m{:>4}",
            name,
            format!("{w}x{h}"),
            frame - enc,
            enc,
            frame,
            one,
            html_all,
            html_n
        );
    }
}

/// Cost of drawing each layer of a design alone (PERF_LAYERS=1).
#[allow(dead_code)]
pub fn per_layer(name: &str, json: &str, w: u32, h: u32, round: bool, fps: u32) {
    let info = info(w, h, round, fps);
    let layers = layers_of(json, w, h);
    let bg: Rgb = serde_json::from_value(serde_json::Value::String("#050a18".into())).unwrap();
    for (i, l) in layers.iter().enumerate() {
        let params = CanvasParams::new(bg, vec![l.clone()]).unwrap();
        let mut r = CanvasRenderer::new(&info, params.clone(), 0).unwrap();
        let slots = params.sensors().len();
        let ms = time(30, |n| r.frame_at(&key_for(slots, n + 1), 0).unwrap());
        println!(
            "  {name} layer {i} ({:?}) {:.0}x{:.0}: {ms:.2} ms",
            std::mem::discriminant(&l.kind),
            l.w,
            l.h
        );
    }
}
