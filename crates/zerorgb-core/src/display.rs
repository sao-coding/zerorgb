//! Device screens (e.g. LCD fans, AIO pump screens).
//!
//! Division of work: the **runtime** decodes user media (images, animated GIFs), applies fit and
//! rotation, resizes to the panel and encodes it in the panel's format. **Drivers** only receive
//! ready-to-send [`EncodedImage`]s. This keeps image codecs out of plugins.

use crate::Rgb;
use serde::{Deserialize, Serialize};

/// One screen exposed by a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// Unique within the device, e.g. "lcd".
    pub id: String,
    pub name: String,
    /// Panel resolution in pixels, in the panel's native orientation.
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub shape: DisplayShape,
    /// Encoding the device accepts.
    #[serde(default)]
    pub format: ImageFormat,
    /// Max useful frame rate for animations. The runtime never sends faster than this.
    #[serde(default = "default_display_fps")]
    pub max_fps: u32,
    /// Largest encoded frame the device accepts, if limited. The runtime lowers encoder quality
    /// until a frame fits.
    #[serde(default)]
    pub max_bytes: Option<u32>,
    /// Whether [`crate::DeviceDriver::set_display_brightness`] is implemented.
    #[serde(default)]
    pub has_brightness: bool,
    /// Some panels fall back to their built-in content when no frame arrives for a while. When
    /// set, the runtime re-sends the current frame at least this often (milliseconds), even for
    /// static images. `None` = send once.
    #[serde(default)]
    pub keepalive_ms: Option<u32>,
    /// Clockwise rotation (0, 90, 180, 270) the runtime applies after the user's own rotation, to
    /// compensate a panel that is mounted turned. The user sees the image upright at rotation 0.
    #[serde(default)]
    pub rotation_offset: u16,
    /// Optional hardware two-layer compositor capabilities (static/H.264 background + PNG overlay).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<DisplayLayersCapability>,
}

/// Hardware two-layer compositor capabilities declared by a display device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayLayersCapability {
    /// Maximum overlay PNG updates per second accepted by the device.
    pub overlay_max_fps: u32,
    /// Maximum PNG overlay payload in bytes, if limited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_max_bytes: Option<u32>,
    /// Whether the background layer accepts H.264 Annex-B video streaming.
    #[serde(default)]
    pub h264: bool,
    /// Maximum H.264 stream chunk size in bytes when `h264` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h264_chunk_bytes: Option<u32>,
    /// Suggested poll interval in milliseconds when waiting for the device's H.264 buffer to drain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h264_poll_ms: Option<u32>,
    /// Default value for per-screen `hardware_layers` when the user has not toggled it.
    #[serde(default = "default_layers_enabled")]
    pub default_enabled: bool,
}

fn default_layers_enabled() -> bool {
    true
}

fn default_display_fps() -> u32 {
    20
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayShape {
    #[default]
    Rect,
    /// Round panel; pixels outside the inscribed circle are invisible.
    Circle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    /// Baseline JPEG, 8-bit YCbCr.
    #[default]
    Jpeg,
    /// Raw RGB888, row-major, no padding.
    Rgb888,
    /// Raw RGB565 little-endian, row-major.
    Rgb565Le,
}

/// What a screen should show (user-facing state, persisted like lighting modes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DisplayMode {
    /// Black frame (and brightness 0 when supported).
    Off,
    /// Solid color.
    Color { color: Rgb },
    /// Image or animated GIF from a local file. Animated media loops at its own frame timing,
    /// capped at the display's `max_fps`.
    Media {
        path: String,
        #[serde(default)]
        fit: FitMode,
    },
    /// Live sensor gauge drawn by the runtime (refreshed about once per second).
    Gauge {
        /// Built-in gauge style id: `"ring"` (default) or `"minimal"`.
        #[serde(default = "default_gauge_style")]
        style: String,
        /// Sensor key from the sensor hub, e.g. `"gpu0:temp"`, `"system:cpu.temp"`, `"system:cpu.load"`.
        sensor: String,
        /// Optional short label (defaults to a name derived from the sensor key, e.g. `GPU`, `CPU`).
        #[serde(default)]
        label: Option<String>,
        /// Gauge scale minimum.
        #[serde(default)]
        min: f32,
        /// Gauge scale maximum.
        #[serde(default = "default_gauge_max")]
        max: f32,
        /// Primary accent color (arc / highlight).
        #[serde(default = "default_gauge_accent")]
        accent: Rgb,
        /// Background color (used when `background` is `None`).
        #[serde(default)]
        background_color: Rgb,
        /// Optional static image or animated GIF used as background (dimmed for legibility).
        #[serde(default)]
        background: Option<String>,
        /// End color of the sweep gradient (`None` = derived from `accent`).
        #[serde(default)]
        accent_end: Option<Rgb>,
        /// Color of the texts (default white).
        #[serde(default = "default_text_color")]
        text_color: Rgb,
        /// Small text below the value (`None` = derived from the sensor unit: TEMP, LOAD, RPM, ...).
        #[serde(default)]
        sublabel: Option<String>,
    },
    /// Widget panel for wide screens (e.g. 8.8" 1920x480): system clock plus several sensors.
    Panel {
        /// Built-in panel layout id: `"dashboard"` (default) or `"minimal_bar"`.
        #[serde(default = "default_panel_layout")]
        layout: String,
        /// Optional ordered sensor keys bound to the layout's slots (defaults to
        /// [`default_panel_sensors`]; at most [`PANEL_MAX_SLOTS`] are shown).
        #[serde(default)]
        sensors: Vec<String>,
        /// Primary accent color.
        #[serde(default = "default_gauge_accent")]
        accent: Rgb,
        /// Background color (used when `background` is `None`).
        #[serde(default)]
        background_color: Rgb,
        /// Optional static image or animated GIF used as background (dimmed for legibility).
        #[serde(default)]
        background: Option<String>,
        /// Free widget list. When non-empty it replaces `layout` + `sensors`.
        #[serde(default)]
        widgets: Vec<PanelWidget>,
    },
    /// A screen design: a background plus an ordered list of widgets (built-in and HTML).
    ///
    /// `Gauge` and `Panel` are older forms of the same thing; they still load, and the
    /// runtime turns them into a design when they are read (see `zerorgb_display::migrate`).
    #[serde(alias = "design")]
    Canvas {
        #[serde(default)]
        background_color: Rgb,
        /// Optional image or animated GIF drawn under the widgets (dimmed for legibility).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(default)]
        layers: Vec<CanvasLayer>,
    },
}

/// Maximum number of layers allowed in a [`DisplayMode::Canvas`].
pub const CANVAS_MAX_LAYERS: usize = 24;

/// Font family for canvas widgets (mapped to system fonts with per-glyph CJK fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    #[default]
    Sans,
    Condensed,
    Mono,
    Serif,
}

/// Text styling shared by canvas widgets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextStyle {
    #[serde(default)]
    pub font: FontFamily,
    #[serde(default)]
    pub bold: bool,
    #[serde(default = "default_text_color")]
    pub color: Rgb,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: FontFamily::Sans,
            bold: false,
            color: Rgb::WHITE,
        }
    }
}

/// Sensor binding and numeric range shared by gauge/bar/value canvas widgets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValueSource {
    pub sensor: String,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "default_gauge_max")]
    pub max: f32,
    #[serde(default)]
    pub decimals: u8,
    /// Use the natural full scale of the sensor's unit (from 0) instead of `min`/`max`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_scale: bool,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if signature"
)]
fn is_false(v: &bool) -> bool {
    !*v
}

/// Solid or two-stop gradient fill for widget arcs and bars.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Paint {
    Solid { color: Rgb },
    Gradient { from: Rgb, to: Rgb },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingStyle {
    #[default]
    Full,
    Arc,
    /// Big number with a thin bar below (the old "minimal" gauge).
    Minimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarStyle {
    #[default]
    Stacked,
    Inline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockFormat {
    #[default]
    HhMm,
    HhMmSs,
    H12Mm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    #[default]
    Iso,
    Dots,
    Weekday,
    Long,
}

fn default_ring_thickness() -> f32 {
    0.12
}

/// Horizontal text alignment inside a canvas layer's bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Content of one [`CanvasLayer`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CanvasLayerKind {
    Image {
        path: String,
        #[serde(default)]
        fit: FitMode,
    },
    Text {
        #[serde(default)]
        text: String,
        #[serde(default = "default_canvas_font_size")]
        font_size: f32,
        #[serde(default = "default_text_color")]
        color: Rgb,
        #[serde(default)]
        align: TextAlign,
    },
    Sensor {
        sensor: String,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default = "default_canvas_font_size")]
        font_size: f32,
        #[serde(default = "default_text_color")]
        color: Rgb,
        #[serde(default)]
        align: TextAlign,
    },
    Ring {
        source: ValueSource,
        #[serde(default)]
        style: RingStyle,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        fill: Paint,
        track: Rgb,
        #[serde(default = "default_ring_thickness")]
        thickness: f32,
        #[serde(default)]
        text: TextStyle,
        /// Draw on a glass card (the dashboard look) instead of bare.
        #[serde(default, skip_serializing_if = "is_false")]
        card: bool,
    },
    Bar {
        source: ValueSource,
        #[serde(default)]
        style: BarStyle,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        fill: Paint,
        track: Rgb,
        #[serde(default)]
        text: TextStyle,
        #[serde(default, skip_serializing_if = "is_false")]
        card: bool,
    },
    Value {
        source: ValueSource,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        text: TextStyle,
        #[serde(default)]
        accent: Option<Rgb>,
        /// End color of the accent pill (card only; derived from `accent` when unset).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent_end: Option<Rgb>,
        #[serde(default, skip_serializing_if = "is_false")]
        card: bool,
    },
    Clock {
        #[serde(default)]
        format: ClockFormat,
        #[serde(default)]
        text: TextStyle,
        /// Glass card with the date line and an accent pill (the dashboard clock).
        #[serde(default, skip_serializing_if = "is_false")]
        card: bool,
        /// Accent of the card's pill (card only).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent: Option<Paint>,
    },
    Date {
        #[serde(default)]
        format: DateFormat,
        #[serde(default)]
        text: TextStyle,
    },
    /// An installed HTML widget (`%APPDATA%\zerorgb\widgets\<id>`), rendered at the layer's size.
    Html {
        #[serde(alias = "theme")]
        widget: String,
        /// Version of the widget package the design was made with (informational).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default)]
        params: serde_json::Map<String, serde_json::Value>,
    },
}

/// One widget of a design, positioned in upright screen pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasLayer {
    #[serde(default)]
    pub id: String,
    pub kind: CanvasLayerKind,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default = "default_layer_size")]
    pub w: f32,
    #[serde(default = "default_layer_size")]
    pub h: f32,
    /// Clockwise rotation in degrees around the layer's center.
    #[serde(default)]
    pub rotation: f32,
    /// Opacity in `0.0..=1.0`.
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Prevents moving, resizing, or editing in the UI.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

fn default_layer_size() -> f32 {
    100.0
}

fn default_canvas_font_size() -> f32 {
    24.0
}

fn default_opacity() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

/// What one panel widget shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelWidgetKind {
    /// 360 degree gradient ring with the value inside.
    Ring,
    /// Horizontal gradient progress bar.
    Bar,
    /// Large time and date.
    Clock,
    /// Huge number card.
    Value,
}

fn default_widget_kind() -> PanelWidgetKind {
    PanelWidgetKind::Ring
}

/// One card of a [`DisplayMode::Panel`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelWidget {
    #[serde(default = "default_widget_kind")]
    pub kind: PanelWidgetKind,
    /// Sensor key (ignored for `Clock`).
    #[serde(default)]
    pub sensor: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub sublabel: Option<String>,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "default_gauge_max")]
    pub max: f32,
    /// Optional per-widget accent override (falls back to the panel `accent`).
    #[serde(default)]
    pub accent: Option<Rgb>,
    #[serde(default)]
    pub accent_end: Option<Rgb>,
}

/// Most widgets a panel shows.
pub const PANEL_MAX_WIDGETS: usize = 8;

fn default_text_color() -> Rgb {
    Rgb::WHITE
}

/// Panel layouts the renderer knows.
pub const PANEL_LAYOUTS: [&str; 2] = ["dashboard", "minimal_bar"];
/// Most sensor slots a panel layout shows.
pub const PANEL_MAX_SLOTS: usize = 4;

pub fn default_panel_layout() -> String {
    "dashboard".into()
}

/// Sensors a panel shows when none are configured.
pub fn default_panel_sensors() -> Vec<String> {
    [
        "gpu0:temp",
        "gpu0:load",
        "system:cpu.load",
        "system:ram.load",
    ]
    .map(String::from)
    .to_vec()
}

/// Gauge styles the renderer knows.
pub const GAUGE_STYLES: [&str; 2] = ["ring", "minimal"];

pub fn default_gauge_style() -> String {
    "ring".into()
}

fn default_gauge_max() -> f32 {
    100.0
}

fn default_gauge_accent() -> Rgb {
    Rgb::new(0x00, 0xe5, 0xff)
}

impl Default for DisplayMode {
    /// Untouched screens keep whatever the device shows; the runtime only sends something
    /// once the user picks a mode. This default is used for brand-new state entries.
    fn default() -> Self {
        DisplayMode::Off
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    /// Fill the panel, cropping the overflow (center crop).
    #[default]
    Cover,
    /// Fit inside the panel, letterboxed with black.
    Contain,
    Stretch,
}

/// Full per-screen user state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayState {
    #[serde(default)]
    pub mode: DisplayMode,
    /// 0..=100. Applied with `set_display_brightness` when supported.
    #[serde(default = "d80")]
    pub brightness: u8,
    /// Clockwise rotation applied by the runtime before encoding: 0, 90, 180 or 270.
    #[serde(default)]
    pub rotation: u16,
    /// Use hardware two-layer compositor (background + transparent widget overlay) when
    /// supported by the display. `None` follows the device capability's `default_enabled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_layers: Option<bool>,
}

impl DisplayState {
    /// Returns true if hardware two-layer compositing should be used for `info`.
    pub fn use_hardware_layers(&self, info: &DisplayInfo) -> bool {
        info.layers
            .as_ref()
            .is_some_and(|cap| self.hardware_layers.unwrap_or(cap.default_enabled))
    }
}

fn d80() -> u8 {
    80
}

impl Default for DisplayState {
    fn default() -> Self {
        Self {
            mode: DisplayMode::default(),
            brightness: 80,
            rotation: 0,
            hardware_layers: None,
        }
    }
}

/// One encoded frame, ready for the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedImage {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_gauge_and_panel_json_still_loads() {
        let g: DisplayMode =
            serde_json::from_str(r##"{"mode":"gauge","sensor":"gpu0:temp","accent":"#ff00aa"}"##)
                .unwrap();
        let DisplayMode::Gauge {
            accent_end,
            text_color,
            sublabel,
            ..
        } = g
        else {
            panic!("gauge")
        };
        assert_eq!((accent_end, text_color, sublabel), (None, Rgb::WHITE, None));
        let p: DisplayMode =
            serde_json::from_str(r#"{"mode":"panel","layout":"dashboard","sensors":["a"]}"#)
                .unwrap();
        let DisplayMode::Panel {
            widgets, sensors, ..
        } = p
        else {
            panic!("panel")
        };
        assert_eq!(widgets, []);
        assert_eq!(sensors, ["a"]);
    }

    #[test]
    fn panel_widgets_round_trip_with_defaults() {
        let p: DisplayMode = serde_json::from_str(
            r##"{"mode":"panel","widgets":[{"sensor":"gpu0:temp"},{"kind":"clock"},{"kind":"bar","sensor":"x","max":3000,"accent":"#112233"}]}"##,
        )
        .unwrap();
        let DisplayMode::Panel { widgets, .. } = &p else {
            panic!("panel")
        };
        assert_eq!(widgets[0].kind, PanelWidgetKind::Ring);
        assert_eq!((widgets[0].min, widgets[0].max), (0.0, 100.0));
        assert_eq!(widgets[1].kind, PanelWidgetKind::Clock);
        assert_eq!(widgets[2].accent, Some(Rgb::new(0x11, 0x22, 0x33)));
        let back: DisplayMode = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn canvas_serde_round_trip_and_minimal_defaults() {
        let minimal: DisplayMode = serde_json::from_str(
            r#"{"mode":"canvas","layers":[{"kind":{"type":"text","text":"Hi"}},{"kind":{"type":"image","path":"a.png"}},{"kind":{"type":"sensor","sensor":"gpu0:temp"}}]}"#,
        )
        .unwrap();
        let DisplayMode::Canvas {
            background_color,
            layers,
            ..
        } = &minimal
        else {
            panic!("canvas")
        };
        assert_eq!(*background_color, Rgb::BLACK);
        assert_eq!(layers.len(), 3);
        assert_eq!(
            (layers[0].opacity, layers[0].visible, layers[0].rotation),
            (1.0, true, 0.0)
        );
        assert_eq!((layers[0].w, layers[0].h), (100.0, 100.0));
        let CanvasLayerKind::Text {
            font_size,
            color,
            align,
            ..
        } = &layers[0].kind
        else {
            panic!("text")
        };
        assert_eq!(
            (*font_size, *color, *align),
            (24.0, Rgb::WHITE, TextAlign::Center)
        );
        let CanvasLayerKind::Image { fit, .. } = &layers[1].kind else {
            panic!("image")
        };
        assert_eq!(*fit, FitMode::Cover);
        let CanvasLayerKind::Sensor { format, unit, .. } = &layers[2].kind else {
            panic!("sensor")
        };
        assert_eq!((format.as_deref(), unit.as_deref()), (None, None));

        let back: DisplayMode =
            serde_json::from_str(&serde_json::to_string(&minimal).unwrap()).unwrap();
        assert_eq!(back, minimal);
    }

    #[test]
    fn canvas_v2_widget_layers_serde_round_trip() {
        let v2: DisplayMode = serde_json::from_str(
            r##"{"mode":"canvas","layers":[
                {"kind":{"type":"ring","source":{"sensor":"gpu0:temp"},"fill":{"type":"gradient","from":"#00e5ff","to":"#7c3aed"},"track":"#1e293b"}},
                {"kind":{"type":"bar","source":{"sensor":"system:cpu.load","decimals":1},"style":"inline","fill":{"type":"solid","color":"#22c55e"},"track":"#1e293b"}},
                {"kind":{"type":"value","source":{"sensor":"system:ram.load"},"accent":"#f59e0b"}},
                {"kind":{"type":"clock","format":"hh_mm_ss"}},
                {"kind":{"type":"date","format":"long"}}
            ]}"##,
        )
        .unwrap();
        let DisplayMode::Canvas { layers, .. } = &v2 else {
            panic!("canvas")
        };
        assert_eq!(layers.len(), 5);
        assert!(matches!(
            &layers[0].kind,
            CanvasLayerKind::Ring { style: RingStyle::Full, thickness, .. } if (*thickness - 0.12).abs() < 1e-6
        ));
        assert!(matches!(
            &layers[1].kind,
            CanvasLayerKind::Bar { style: BarStyle::Inline, source, .. } if source.decimals == 1
        ));
        assert!(matches!(
            &layers[3].kind,
            CanvasLayerKind::Clock {
                format: ClockFormat::HhMmSs,
                ..
            }
        ));
        assert!(matches!(
            &layers[4].kind,
            CanvasLayerKind::Date {
                format: DateFormat::Long,
                ..
            }
        ));
        let back: DisplayMode = serde_json::from_str(&serde_json::to_string(&v2).unwrap()).unwrap();
        assert_eq!(back, v2);
    }

    #[test]
    fn html_widget_layer_serde_round_trip_and_old_theme_key() {
        let canvas: DisplayMode = serde_json::from_str(
            r##"{"mode":"canvas","layers":[{"kind":{"type":"html","widget":"ring","params":{"accent":"#00e5ff"}}},{"kind":{"type":"html","theme":"old-id"}}]}"##,
        )
        .unwrap();
        let DisplayMode::Canvas { layers, .. } = &canvas else {
            panic!("canvas")
        };
        assert!(matches!(
            &layers[0].kind,
            CanvasLayerKind::Html { widget, params, .. } if widget == "ring" && params.get("accent").and_then(|v| v.as_str()) == Some("#00e5ff")
        ));
        assert!(matches!(
            &layers[1].kind,
            CanvasLayerKind::Html { widget, .. } if widget == "old-id"
        ));
        let back: DisplayMode =
            serde_json::from_str(&serde_json::to_string(&canvas).unwrap()).unwrap();
        assert_eq!(back, canvas);
    }

    #[test]
    fn design_alias_and_background_round_trip() {
        let d: DisplayMode = serde_json::from_str(
            r#"{"mode":"design","background":"C:/a.gif","layers":[{"kind":{"type":"clock","card":true}}]}"#,
        )
        .unwrap();
        let DisplayMode::Canvas {
            background, layers, ..
        } = &d
        else {
            panic!("canvas")
        };
        assert_eq!(background.as_deref(), Some("C:/a.gif"));
        assert!(matches!(
            &layers[0].kind,
            CanvasLayerKind::Clock { card: true, .. }
        ));
    }
}
