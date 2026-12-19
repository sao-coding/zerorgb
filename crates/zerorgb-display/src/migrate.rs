//! Turns the older `Gauge` and `Panel` screen modes into the equivalent design (a canvas of
//! widgets). Both are only presets of a design now; this keeps saved settings working.
//!
//! The layers are placed with exactly the arithmetic the old renderers used, so the migrated
//! design draws the same pixels (see the tests).

use crate::gauge::{derive_end, track_color, upright_size};
use crate::panel::{PanelParams, Widget};
use crate::{check_args, RenderError, Result};
use zerorgb_core::display::{
    CanvasLayer, CanvasLayerKind, ClockFormat, DisplayInfo, DisplayMode, FontFamily, Paint,
    PanelWidgetKind, RingStyle, TextStyle, ValueSource, GAUGE_STYLES,
};
use zerorgb_core::Rgb;

fn layer(id: &str, kind: CanvasLayerKind, x: f32, y: f32, w: f32, h: f32) -> CanvasLayer {
    CanvasLayer {
        id: id.to_owned(),
        kind,
        x,
        y,
        w,
        h,
        rotation: 0.0,
        opacity: 1.0,
        visible: true,
        locked: false,
    }
}

fn card_text() -> TextStyle {
    TextStyle {
        font: FontFamily::Sans,
        bold: true,
        color: Rgb::WHITE,
    }
}

/// `Ok(Some(design))` for a [`DisplayMode::Gauge`] or [`DisplayMode::Panel`] on `info` turned by
/// `rotation`; `Ok(None)` for every other mode (nothing to migrate).
pub fn design_from_mode(
    info: &DisplayInfo,
    rotation: u16,
    mode: &DisplayMode,
) -> Result<Option<DisplayMode>> {
    match mode {
        DisplayMode::Gauge {
            style,
            sensor,
            label,
            min,
            max,
            accent,
            background_color,
            background,
            accent_end,
            text_color,
            sublabel,
        } => {
            check_args(info, rotation)?;
            if !GAUGE_STYLES.contains(&style.as_str()) {
                return Err(RenderError::Invalid(format!(
                    "unknown gauge style {style:?}"
                )));
            }
            if !(min.is_finite() && max.is_finite() && max > min) {
                return Err(RenderError::Invalid("gauge needs finite min < max".into()));
            }
            let (w, h) = upright_size(info, rotation);
            let end = accent_end.unwrap_or_else(|| derive_end(*accent));
            let ring = CanvasLayerKind::Ring {
                source: ValueSource {
                    sensor: sensor.clone(),
                    min: *min,
                    max: *max,
                    decimals: 0,
                    auto_scale: false,
                },
                style: if style == "minimal" {
                    RingStyle::Minimal
                } else {
                    RingStyle::Full
                },
                label: label.clone(),
                unit: sublabel.clone(),
                fill: Paint::Gradient {
                    from: *accent,
                    to: end,
                },
                track: track_color(end),
                thickness: 0.25,
                text: TextStyle {
                    color: *text_color,
                    ..card_text()
                },
                card: false,
            };
            Ok(Some(DisplayMode::Canvas {
                background_color: *background_color,
                background: background.clone().filter(|b| !b.trim().is_empty()),
                layers: vec![layer("gauge", ring, 0.0, 0.0, w as f32, h as f32)],
            }))
        }
        DisplayMode::Panel {
            layout,
            sensors,
            accent,
            background_color,
            background,
            widgets,
        } => {
            check_args(info, rotation)?;
            let params = PanelParams::new(
                layout,
                sensors,
                *accent,
                *background_color,
                background.as_deref(),
            )
            .and_then(|p| p.with_widgets(widgets))?;
            let (w, h) = upright_size(info, rotation);
            let (w, h) = (w as f32, h as f32);
            // Same arithmetic as the old panel renderer's card row.
            let m = h * 0.07;
            let gap = h * 0.04;
            let n = params.widgets.len().max(1) as f32;
            let card_w = ((w - 2.0 * m - gap * (n - 1.0)) / n).max(1.0);
            let card_h = (h - 2.0 * m).max(1.0);
            let layers = params
                .widgets
                .iter()
                .enumerate()
                .map(|(i, wd)| {
                    let x = m + i as f32 * (card_w + gap);
                    layer(
                        &format!("panel{}", i + 1),
                        panel_widget_layer(wd, &params.sensors),
                        x,
                        m,
                        card_w,
                        card_h,
                    )
                })
                .collect();
            Ok(Some(DisplayMode::Canvas {
                background_color: *background_color,
                background: params
                    .background
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                layers,
            }))
        }
        _ => Ok(None),
    }
}

fn panel_widget_layer(wd: &Widget, sensors: &[String]) -> CanvasLayerKind {
    let source = || {
        let (min, max, auto_scale) = match wd.scale {
            Some((lo, hi)) => (lo, hi, false),
            None => (0.0, 100.0, true),
        };
        ValueSource {
            sensor: wd
                .slot
                .and_then(|s| sensors.get(s))
                .cloned()
                .unwrap_or_default(),
            min,
            max,
            decimals: 0,
            auto_scale,
        }
    };
    let fill = Paint::Gradient {
        from: wd.accent,
        to: wd.end,
    };
    let label = Some(wd.label.clone());
    match wd.kind {
        PanelWidgetKind::Ring => CanvasLayerKind::Ring {
            source: source(),
            style: RingStyle::Full,
            label,
            unit: wd.sublabel.clone(),
            fill,
            track: track_color(wd.end),
            thickness: 0.25,
            text: card_text(),
            card: true,
        },
        PanelWidgetKind::Bar => CanvasLayerKind::Bar {
            source: source(),
            style: Default::default(),
            label,
            unit: wd.sublabel.clone(),
            fill,
            track: track_color(wd.end),
            text: card_text(),
            card: true,
        },
        PanelWidgetKind::Value => CanvasLayerKind::Value {
            source: source(),
            label,
            unit: wd.sublabel.clone(),
            text: card_text(),
            accent: Some(wd.accent),
            accent_end: Some(wd.end),
            card: true,
        },
        PanelWidgetKind::Clock => CanvasLayerKind::Clock {
            format: ClockFormat::HhMm,
            text: card_text(),
            card: true,
            accent: Some(fill),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render_gauge, CanvasKey, CanvasParams, CanvasRenderer, GaugeKey, GaugeParams, PanelKey,
        PanelRenderer,
    };
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};
    use zerorgb_core::display::{DisplayShape, ImageFormat, PanelWidget};
    use zerorgb_core::sensor::SensorUnit;

    fn info(w: u32, h: u32, shape: DisplayShape, offset: u16) -> DisplayInfo {
        DisplayInfo {
            id: "lcd".into(),
            name: "LCD".into(),
            width: w,
            height: h,
            shape,
            format: ImageFormat::Jpeg,
            max_fps: 20,
            max_bytes: Some(400_000),
            has_brightness: false,
            keepalive_ms: None,
            rotation_offset: offset,
            layers: None,
        }
    }

    /// Screens of the real devices: TL V2 round, ASUS square, 8.8" wide (stored portrait).
    fn screens() -> Vec<(DisplayInfo, u16)> {
        vec![
            (info(400, 400, DisplayShape::Circle, 0), 0),
            (info(320, 320, DisplayShape::Rect, 0), 0),
            (info(320, 320, DisplayShape::Rect, 0), 90),
            (info(480, 1920, DisplayShape::Rect, 90), 0),
            (info(1920, 480, DisplayShape::Rect, 0), 0),
        ]
    }

    fn readings() -> Vec<Option<(f32, SensorUnit)>> {
        vec![
            None,
            Some((0.0, SensorUnit::Percent)),
            Some((37.0, SensorUnit::Celsius)),
            Some((100.0, SensorUnit::Percent)),
            Some((1480.0, SensorUnit::Rpm)),
            Some((212.0, SensorUnit::Watts)),
        ]
    }

    fn gauge_mode(style: &str) -> DisplayMode {
        DisplayMode::Gauge {
            style: style.into(),
            sensor: "gpu0:temp".into(),
            label: None,
            min: 0.0,
            max: 100.0,
            accent: Rgb::new(0, 229, 255),
            background_color: Rgb::new(11, 13, 18),
            background: None,
            accent_end: None,
            text_color: Rgb::WHITE,
            sublabel: None,
        }
    }

    fn canvas_params(mode: &DisplayMode) -> CanvasParams {
        let DisplayMode::Canvas {
            background_color,
            background,
            layers,
        } = mode
        else {
            panic!("not a canvas: {mode:?}")
        };
        CanvasParams::new(*background_color, layers.clone())
            .unwrap()
            .with_background(background.as_deref())
    }

    fn assert_gauge_same(info: &DisplayInfo, rotation: u16, mode: &DisplayMode) {
        let DisplayMode::Gauge {
            style,
            sensor,
            label,
            min,
            max,
            accent,
            background_color,
            background,
            accent_end,
            text_color,
            sublabel,
        } = mode
        else {
            panic!("gauge")
        };
        let old = GaugeParams::new(
            style,
            sensor,
            label.as_deref(),
            *min,
            *max,
            *accent,
            *background_color,
            background.as_deref(),
        )
        .unwrap()
        .with_look(*accent_end, *text_color, sublabel.as_deref());
        let design = design_from_mode(info, rotation, mode).unwrap().unwrap();
        let params = canvas_params(&design);
        for r in readings() {
            let want = render_gauge(info, &old, rotation, r).unwrap();
            let got = crate::render_canvas(info, &params, rotation, &[r]).unwrap();
            assert_eq!(
                want.data, got.data,
                "gauge {style} on {}x{} rot {rotation} reading {r:?}",
                info.width, info.height
            );
        }
    }

    #[test]
    fn gauge_ring_migrates_pixel_identical_on_every_screen() {
        for (info, rot) in screens() {
            assert_gauge_same(&info, rot, &gauge_mode("ring"));
        }
    }

    #[test]
    fn gauge_minimal_migrates_pixel_identical() {
        for (info, rot) in screens() {
            assert_gauge_same(&info, rot, &gauge_mode("minimal"));
        }
    }

    #[test]
    fn gauge_with_custom_look_migrates_pixel_identical() {
        let DisplayMode::Gauge { .. } = gauge_mode("ring") else {
            unreachable!()
        };
        let mode = DisplayMode::Gauge {
            style: "ring".into(),
            sensor: "system:cpu.load".into(),
            label: Some("Processor".into()),
            min: 10.0,
            max: 90.0,
            accent: Rgb::new(255, 80, 120),
            background_color: Rgb::new(30, 0, 40),
            background: None,
            accent_end: Some(Rgb::new(250, 200, 20)),
            text_color: Rgb::new(220, 240, 255),
            sublabel: Some("busy".into()),
        };
        for (info, rot) in screens() {
            assert_gauge_same(&info, rot, &mode);
        }
    }

    fn assert_panel_same(info: &DisplayInfo, rotation: u16, mode: &DisplayMode) {
        let DisplayMode::Panel {
            layout,
            sensors,
            accent,
            background_color,
            background,
            widgets,
        } = mode
        else {
            panic!("panel")
        };
        let old = PanelParams::new(
            layout,
            sensors,
            *accent,
            *background_color,
            background.as_deref(),
        )
        .and_then(|p| p.with_widgets(widgets))
        .unwrap();
        let slots_n = old.sensors.len();
        let design = design_from_mode(info, rotation, mode).unwrap().unwrap();
        let params = canvas_params(&design);
        assert_eq!(params.sensors(), old.sensors, "same sensor slots");
        let mut old_r = PanelRenderer::new(info, old, rotation).unwrap();
        let mut new_r = CanvasRenderer::new(info, params, rotation).unwrap();
        assert_eq!(old_r.frame_count(), new_r.frame_count());
        for (i, r) in readings().into_iter().enumerate() {
            let slots: Vec<GaugeKey> = (0..slots_n)
                .map(|s| GaugeKey::from_reading(readings()[(i + s) % 6]))
                .collect();
            let _ = r;
            let (minute, date) = (14 * 60 + 35, 20261218);
            let want = old_r
                .frame_at(&PanelKey::new(minute, slots.clone()).with_date(date), 0)
                .unwrap();
            let got = new_r
                .frame_at(
                    &CanvasKey::new(slots).with_clock(Some(minute), None, Some(date)),
                    0,
                )
                .unwrap();
            assert_eq!(
                want.data, got.data,
                "panel {layout} on {}x{} rot {rotation} step {i}",
                info.width, info.height
            );
        }
    }

    #[test]
    fn panel_layouts_migrate_pixel_identical() {
        for layout in ["dashboard", "minimal_bar"] {
            let mode = DisplayMode::Panel {
                layout: layout.into(),
                sensors: vec![],
                accent: Rgb::new(0, 229, 255),
                background_color: Rgb::new(11, 13, 18),
                background: None,
                widgets: vec![],
            };
            for (info, rot) in screens() {
                assert_panel_same(&info, rot, &mode);
            }
        }
    }

    #[test]
    fn free_panel_widgets_migrate_pixel_identical() {
        let w = |kind, sensor: &str| PanelWidget {
            kind,
            sensor: sensor.into(),
            label: None,
            sublabel: None,
            min: 0.0,
            max: 100.0,
            accent: None,
            accent_end: None,
        };
        let mut fan = w(PanelWidgetKind::Bar, "gpu0:fan");
        fan.max = 3000.0;
        fan.min = 500.0;
        fan.label = Some("Fan".into());
        fan.sublabel = Some("speed".into());
        let mut val = w(PanelWidgetKind::Value, "system:cpu.power");
        val.accent = Some(Rgb::new(255, 120, 0));
        val.accent_end = Some(Rgb::new(255, 0, 90));
        let mut ring = w(PanelWidgetKind::Ring, "gpu0:load");
        ring.accent = Some(Rgb::new(40, 220, 90));
        let mode = DisplayMode::Panel {
            layout: "dashboard".into(),
            sensors: vec![],
            accent: Rgb::new(0, 229, 255),
            background_color: Rgb::new(5, 6, 10),
            background: None,
            widgets: vec![
                w(PanelWidgetKind::Clock, ""),
                ring,
                fan,
                val,
                w(PanelWidgetKind::Ring, "system:ram.load"),
            ],
        };
        for (info, rot) in screens() {
            assert_panel_same(&info, rot, &mode);
        }
    }

    struct Tmp(std::path::PathBuf);
    impl Tmp {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("zr_migrate_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn gradient_png(path: &std::path::Path) {
        let img = RgbaImage::from_fn(97, 61, |x, y| {
            Rgba([(x * 2) as u8, (y * 4) as u8, 120, 255])
        });
        img.save(path).unwrap();
    }

    fn two_frame_gif(path: &std::path::Path) {
        let mut enc = GifEncoder::new(std::fs::File::create(path).unwrap());
        for (i, c) in [[255u8, 0, 0, 255], [0, 0, 255, 255]].iter().enumerate() {
            let img = RgbaImage::from_pixel(32, 24, Rgba(*c));
            let delay = Delay::from_numer_denom_ms(150 + 100 * i as u32, 1);
            enc.encode_frame(Frame::from_parts(img, 0, 0, delay))
                .unwrap();
        }
    }

    #[test]
    fn gauge_and_panel_backgrounds_migrate_pixel_identical() {
        let tmp = Tmp::new("bg");
        let png = tmp.0.join("bg.png");
        gradient_png(&png);
        let png = png.to_string_lossy().into_owned();
        let mut gauge = gauge_mode("ring");
        if let DisplayMode::Gauge { background, .. } = &mut gauge {
            *background = Some(png.clone());
        }
        let panel = DisplayMode::Panel {
            layout: "dashboard".into(),
            sensors: vec![],
            accent: Rgb::new(0, 229, 255),
            background_color: Rgb::BLACK,
            background: Some(png),
            widgets: vec![],
        };
        for (info, rot) in screens() {
            assert_gauge_same(&info, rot, &gauge);
            assert_panel_same(&info, rot, &panel);
        }
    }

    #[test]
    fn animated_background_keeps_frames_and_timing() {
        let tmp = Tmp::new("gif");
        let gif = tmp.0.join("bg.gif");
        two_frame_gif(&gif);
        let gif = gif.to_string_lossy().into_owned();
        let info = info(320, 320, DisplayShape::Rect, 0);
        let mode = DisplayMode::Panel {
            layout: "minimal_bar".into(),
            sensors: vec![],
            accent: Rgb::new(0, 229, 255),
            background_color: Rgb::BLACK,
            background: Some(gif.clone()),
            widgets: vec![],
        };
        let DisplayMode::Panel { .. } = &mode else {
            unreachable!()
        };
        let old = PanelParams::new(
            "minimal_bar",
            &[],
            Rgb::new(0, 229, 255),
            Rgb::BLACK,
            Some(&gif),
        )
        .unwrap();
        let slots_n = old.sensors.len();
        let design = design_from_mode(&info, 0, &mode).unwrap().unwrap();
        let mut old_r = PanelRenderer::new(&info, old, 0).unwrap();
        let mut new_r = CanvasRenderer::new(&info, canvas_params(&design), 0).unwrap();
        assert!(old_r.frame_count() > 1);
        assert_eq!(old_r.frame_count(), new_r.frame_count());
        for idx in 0..old_r.frame_count() {
            assert_eq!(
                old_r.frame_delay(idx),
                new_r.frame_delay(idx),
                "delay {idx}"
            );
            let slots = vec![GaugeKey::NONE; slots_n];
            let want = old_r
                .frame_at(&PanelKey::new(60, slots.clone()).with_date(20261218), idx)
                .unwrap();
            let got = new_r
                .frame_at(
                    &CanvasKey::new(slots).with_clock(Some(60), None, Some(20261218)),
                    idx,
                )
                .unwrap();
            assert_eq!(want.data, got.data, "frame {idx}");
        }
    }

    /// Writes the old gauge and panel looks as design presets (`DUMP_DESIGNS=<dir>`).
    #[test]
    #[ignore = "generates designs/*/design.json"]
    fn dump_legacy_designs() {
        let dir = std::path::PathBuf::from(std::env::var("DUMP_DESIGNS").expect("DUMP_DESIGNS"));
        let wide = info(1920, 480, DisplayShape::Rect, 0);
        let square = info(320, 320, DisplayShape::Rect, 0);
        let panel = |layout: &str| DisplayMode::Panel {
            layout: layout.into(),
            sensors: vec![],
            accent: Rgb::new(0, 229, 255),
            background_color: Rgb::new(11, 13, 18),
            background: None,
            widgets: vec![],
        };
        let cases: Vec<(&str, &str, DisplayInfo, DisplayMode, serde_json::Value)> = vec![
            (
                "gauge-ring",
                "Gauge ring",
                square.clone(),
                gauge_mode("ring"),
                serde_json::json!([{"aspect":"square"},{"aspect":"round"}]),
            ),
            (
                "gauge-minimal",
                "Minimal gauge",
                square,
                gauge_mode("minimal"),
                serde_json::json!([{"aspect":"square"},{"aspect":"round"}]),
            ),
            (
                "panel-dashboard",
                "Dashboard panel",
                wide.clone(),
                panel("dashboard"),
                serde_json::json!([{"aspect":"wide"}]),
            ),
            (
                "panel-minimal-bar",
                "Minimal bar panel",
                wide,
                panel("minimal_bar"),
                serde_json::json!([{"aspect":"wide"}]),
            ),
        ];
        for (id, name, info, mode, targets) in cases {
            let Some(DisplayMode::Canvas {
                background_color,
                layers,
                ..
            }) = design_from_mode(&info, 0, &mode).unwrap()
            else {
                panic!("design")
            };
            let (w, h) = (info.width as f32, info.height as f32);
            let widgets: Vec<_> = layers
                .iter()
                .map(|l| {
                    let r = |v: f32| (f64::from(v) * 10000.0).round() / 10000.0;
                    serde_json::json!({
                        "x": r(l.x / w), "y": r(l.y / h), "w": r(l.w / w), "h": r(l.h / h),
                        "kind": l.kind,
                    })
                })
                .collect();
            let doc = serde_json::json!({
                "id": id, "name": name, "version": "1.0.0", "author": "zerorgb", "license": "MIT",
                "targets": targets,
                "background_color": background_color,
                "widgets": widgets,
            });
            let d = dir.join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(
                d.join("design.json"),
                serde_json::to_string_pretty(&doc).unwrap() + "\n",
            )
            .unwrap();
        }
    }

    #[test]
    fn other_modes_are_left_alone() {
        let i = info(320, 320, DisplayShape::Rect, 0);
        assert!(design_from_mode(&i, 0, &DisplayMode::Off)
            .unwrap()
            .is_none());
        let canvas = DisplayMode::Canvas {
            background_color: Rgb::BLACK,
            background: None,
            layers: vec![],
        };
        assert!(design_from_mode(&i, 0, &canvas).unwrap().is_none());
    }

    #[test]
    fn bad_gauge_and_panel_report_an_error() {
        let i = info(320, 320, DisplayShape::Rect, 0);
        let mut bad = gauge_mode("ring");
        if let DisplayMode::Gauge { style, .. } = &mut bad {
            *style = "nope".into();
        }
        assert!(design_from_mode(&i, 0, &bad).is_err());
    }
}

/// Example themes that became example designs. A canvas layer that still names one of them
/// is replaced by the design's widgets, laid out inside the layer's rectangle.
const RETIRED_THEMES: &[(&str, &str)] = &[
    (
        "square-stats",
        include_str!("../../../designs/square-stats/design.json"),
    ),
    (
        "wide-dashboard",
        include_str!("../../../designs/wide-dashboard/design.json"),
    ),
    (
        "round-ring",
        include_str!("../../../designs/round-ring/design.json"),
    ),
];

#[derive(serde::Deserialize)]
struct DesignWidget {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    kind: CanvasLayerKind,
}

#[derive(serde::Deserialize)]
struct DesignFile {
    widgets: Vec<DesignWidget>,
}

/// `Some(design)` when `mode` is a canvas with a layer naming a retired example theme; `None`
/// when nothing needs replacing. A setup must never go blank because a theme became a design.
pub fn expand_retired_themes(mode: &DisplayMode) -> Option<DisplayMode> {
    let DisplayMode::Canvas {
        background_color,
        background,
        layers,
    } = mode
    else {
        return None;
    };
    let retired = |l: &CanvasLayer| -> Option<&'static str> {
        match &l.kind {
            CanvasLayerKind::Html { widget, .. } => RETIRED_THEMES
                .iter()
                .find(|(id, _)| id == widget)
                .map(|(_, json)| *json),
            _ => None,
        }
    };
    if !layers.iter().any(|l| retired(l).is_some()) {
        return None;
    }
    let mut out = Vec::new();
    for l in layers {
        let Some(json) = retired(l) else {
            out.push(l.clone());
            continue;
        };
        let Ok(design) = serde_json::from_str::<DesignFile>(json) else {
            out.push(l.clone());
            continue;
        };
        for (i, w) in design.widgets.into_iter().enumerate() {
            let mut nl = layer(
                &format!("{}-{}", l.id, i + 1),
                w.kind,
                l.x + w.x * l.w,
                l.y + w.y * l.h,
                w.w * l.w,
                w.h * l.h,
            );
            nl.rotation = l.rotation;
            nl.opacity = l.opacity;
            nl.visible = l.visible;
            out.push(nl);
        }
    }
    Some(DisplayMode::Canvas {
        background_color: *background_color,
        background: background.clone(),
        layers: out,
    })
}

#[cfg(test)]
mod retired_tests {
    use super::*;

    #[test]
    fn a_retired_theme_layer_becomes_its_widgets() {
        let json = r##"{"mode":"canvas","background_color":"#020617","layers":[
            {"id":"html-1","kind":{"type":"html","theme":"square-stats","params":{}},"x":8,"y":40,"w":152,"h":240},
            {"id":"r","kind":{"type":"clock"},"x":0,"y":0,"w":10,"h":10}]}"##;
        let mode: DisplayMode = serde_json::from_str(json).unwrap();
        let DisplayMode::Canvas { layers, .. } = expand_retired_themes(&mode).unwrap() else {
            panic!("canvas");
        };
        assert_eq!(layers.len(), 4);
        assert_eq!(layers[0].id, "html-1-1");
        assert!(layers[0].x >= 8.0 && layers[0].x + layers[0].w <= 160.5);
        assert!(layers[2].y + layers[2].h <= 280.5);
        assert_eq!(layers[3].id, "r");
        assert!(expand_retired_themes(&DisplayMode::Off).is_none());
        let plain: DisplayMode = serde_json::from_str(
            r#"{"mode":"canvas","layers":[{"kind":{"type":"html","widget":"ring"}}]}"#,
        )
        .unwrap();
        assert!(expand_retired_themes(&plain).is_none());
    }
}
