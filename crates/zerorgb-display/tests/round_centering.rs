//! Every round (and square) canvas preset must be centered on its screen.

use serde::Deserialize;
use zerorgb_core::display::{CanvasLayer, CanvasLayerKind, DisplayInfo, DisplayShape, ImageFormat};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;
use zerorgb_display::{render_canvas, CanvasParams};

#[derive(Deserialize)]
struct Preset {
    id: String,
    category: String,
    background_color: Rgb,
    layers: Vec<PresetLayer>,
}

#[derive(Deserialize)]
struct PresetLayer {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    kind: CanvasLayerKind,
}

fn info(size: u32, round: bool) -> DisplayInfo {
    DisplayInfo {
        id: "lcd".into(),
        name: "LCD".into(),
        width: size,
        height: size,
        shape: if round {
            DisplayShape::Circle
        } else {
            DisplayShape::Rect
        },
        format: ImageFormat::Rgb888,
        max_fps: 30,
        max_bytes: None,
        has_brightness: false,
        keepalive_ms: None,
        rotation_offset: 0,
        layers: None,
    }
}

/// Center `(x, y)` of the bounding box of pixels that differ from the background.
fn ink_center(rgb: &[u8], size: u32, bg: Rgb) -> (f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..size {
        for x in 0..size {
            let i = ((y * size + x) * 3) as usize;
            let d = rgb[i].abs_diff(bg.r) as u32
                + rgb[i + 1].abs_diff(bg.g) as u32
                + rgb[i + 2].abs_diff(bg.b) as u32;
            if d > 24 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    ((x0 + x1 + 1) as f32 / 2.0, (y0 + y1 + 1) as f32 / 2.0)
}

#[test]
fn presets_are_centered() {
    let presets: Vec<Preset> = serde_json::from_str(include_str!(
        "../../../apps/zerorgb/src/lib/canvas-presets.json"
    ))
    .unwrap();
    let mut failures = Vec::new();
    for p in presets.iter().filter(|p| p.category != "wide") {
        for size in [320u32, 400] {
            let sz = size as f32;
            let layers: Vec<CanvasLayer> = p
                .layers
                .iter()
                .enumerate()
                .map(|(i, l)| CanvasLayer {
                    id: format!("l{i}"),
                    kind: l.kind.clone(),
                    x: (l.x * sz).round(),
                    y: (l.y * sz).round(),
                    w: (l.w * sz).round(),
                    h: (l.h * sz).round(),
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                })
                .collect();
            let params = CanvasParams::new(p.background_color, layers).unwrap();
            let slots = params.sensors().len();
            let readings = vec![Some((100.0, SensorUnit::Percent)); slots];
            let img =
                render_canvas(&info(size, p.category == "round"), &params, 0, &readings).unwrap();
            let (cx, cy) = ink_center(&img.data, size, p.background_color);
            let half = sz / 2.0;
            println!("{} @{size}: ink center ({cx}, {cy})", p.id);
            if (cx - half).abs() > 2.0 || (cy - half).abs() > 2.0 {
                failures.push(format!("{} @{size}: ({cx}, {cy}) vs {half}", p.id));
            }
        }
    }
    assert!(failures.is_empty(), "off-center presets: {failures:#?}");
}
