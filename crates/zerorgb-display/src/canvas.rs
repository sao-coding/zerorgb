//! User-composed layered canvas: images (including animated GIFs), text, sensor values, and
//! widgets (ring, bar, value, clock, date), composited bottom-to-top with `tiny-skia` and `ab_glyph`.

use crate::font;
use crate::gauge::{
    auto_sublabel, color, default_gauge_label, derive_end, draw_minimal_at, draw_ring_custom,
    encode_overlay_png, finish_frame, pill, upright_jpeg, upright_png, upright_size, value_text,
    Backdrop, FrameCache, GaugeKey, RingCustom, GAUGE_CACHE_CAP, MAX_BACKGROUND_FRAMES,
};
use crate::panel::{
    date_parts, draw_bar, draw_card_ring, draw_clock, draw_value, plate, Card, Widget, WEEKDAYS,
};
use crate::{
    check_args, fit_rgba_image, open_rgba_source, RenderError, Result, DEFAULT_GIF_DELAY,
    MIN_GIF_DELAY,
};
use image::imageops::FilterType;
use image::RgbaImage;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use zerorgb_core::display::{
    BarStyle, CanvasLayer, CanvasLayerKind, ClockFormat, DateFormat, DisplayInfo, EncodedImage,
    FitMode, Paint as CanvasPaint, PanelWidgetKind, RingStyle, TextAlign, TextStyle, ValueSource,
    CANVAS_MAX_LAYERS,
};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;

const MAX_TIMELINE_FRAMES: usize = 120;
const MAX_TIMELINE_SECS: f64 = 10.0;
const MAX_CANVAS_FPS: u32 = 30;

/// Reference design dimensions `(width, height)` for each widget kind that is scaled.
pub const REF_BAR_STACKED: (u32, u32) = (360, 60);
pub const REF_BAR_INLINE: (u32, u32) = (480, 40);
pub const REF_VALUE: (u32, u32) = (200, 120);
pub const REF_CLOCK: (u32, u32) = (360, 120);
pub const REF_DATE: (u32, u32) = (360, 60);

/// Everything that decides how a canvas looks except the live sensor readings and clock.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasParams {
    pub background_color: Rgb,
    /// Image or animated GIF drawn under the layers (dimmed).
    pub background: Option<PathBuf>,
    pub layers: Vec<CanvasLayer>,
}

impl CanvasParams {
    pub fn new(background_color: Rgb, layers: Vec<CanvasLayer>) -> Result<Self> {
        if layers.len() > CANVAS_MAX_LAYERS {
            return Err(RenderError::Invalid(format!(
                "a canvas shows at most {CANVAS_MAX_LAYERS} layers"
            )));
        }
        for layer in &layers {
            if !layer.x.is_finite()
                || !layer.y.is_finite()
                || !layer.w.is_finite()
                || !layer.h.is_finite()
                || !layer.rotation.is_finite()
                || !layer.opacity.is_finite()
            {
                return Err(RenderError::Invalid(
                    "canvas layer has non-finite geometry".into(),
                ));
            }
            if let Some(src) = layer_source(&layer.kind) {
                if !(src.min.is_finite() && src.max.is_finite() && src.max > src.min) {
                    return Err(RenderError::Invalid(
                        "canvas widget needs finite min < max".into(),
                    ));
                }
            }
        }
        Ok(Self {
            background_color,
            background: None,
            layers,
        })
    }

    /// Image or GIF under the layers (blank = none).
    #[must_use]
    pub fn with_background(mut self, background: Option<&str>) -> Self {
        self.background = background
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(PathBuf::from);
        self
    }

    /// Sensor keys of all visible sensor-bound layers, in layer order.
    pub fn sensors(&self) -> Vec<String> {
        self.layers
            .iter()
            .filter(|l| l.visible)
            .filter_map(|l| layer_sensor_key(&l.kind))
            .collect()
    }

    /// Decimal precision `(0..=2)` for each entry returned by [`Self::sensors`].
    pub fn slot_decimals(&self) -> Vec<u8> {
        self.layers
            .iter()
            .filter(|l| l.visible)
            .filter_map(|l| match &l.kind {
                CanvasLayerKind::Sensor { sensor, .. } if !sensor.trim().is_empty() => Some(0),
                CanvasLayerKind::Ring { source, .. }
                | CanvasLayerKind::Bar { source, .. }
                | CanvasLayerKind::Value { source, .. }
                    if !source.sensor.trim().is_empty() =>
                {
                    Some(source.decimals.min(2))
                }
                _ => None,
            })
            .collect()
    }

    pub fn needs_minute(&self) -> bool {
        self.layers
            .iter()
            .any(|l| l.visible && matches!(l.kind, CanvasLayerKind::Clock { .. }))
    }

    pub fn needs_second(&self) -> bool {
        self.layers.iter().any(|l| {
            l.visible
                && matches!(
                    l.kind,
                    CanvasLayerKind::Clock {
                        format: ClockFormat::HhMmSs,
                        ..
                    }
                )
        })
    }

    pub fn needs_date(&self) -> bool {
        self.layers.iter().any(|l| {
            l.visible
                && matches!(
                    l.kind,
                    CanvasLayerKind::Date { .. } | CanvasLayerKind::Clock { card: true, .. }
                )
        })
    }
}

fn layer_source(kind: &CanvasLayerKind) -> Option<&ValueSource> {
    match kind {
        CanvasLayerKind::Ring { source, .. }
        | CanvasLayerKind::Bar { source, .. }
        | CanvasLayerKind::Value { source, .. } => Some(source),
        _ => None,
    }
}

fn layer_sensor_key(kind: &CanvasLayerKind) -> Option<String> {
    let raw = match kind {
        CanvasLayerKind::Sensor { sensor, .. } => sensor.trim(),
        CanvasLayerKind::Ring { source, .. }
        | CanvasLayerKind::Bar { source, .. }
        | CanvasLayerKind::Value { source, .. } => source.sensor.trim(),
        _ => return None,
    };
    (!raw.is_empty()).then(|| raw.to_owned())
}

/// What a canvas frame depends on: sensor slots plus optional clock minute/second and date.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanvasKey {
    pub slots: Vec<GaugeKey>,
    pub minute: Option<u16>,
    pub second: Option<u8>,
    pub date: Option<u32>,
}

impl CanvasKey {
    pub fn new(slots: Vec<GaugeKey>) -> Self {
        Self {
            slots,
            minute: None,
            second: None,
            date: None,
        }
    }

    #[must_use]
    pub fn with_clock(
        mut self,
        minute: Option<u16>,
        second: Option<u8>,
        date: Option<u32>,
    ) -> Self {
        self.minute = minute.map(|m| m % (24 * 60));
        self.second = second.map(|s| s % 60);
        self.date = date;
        self
    }
}

type CanvasCache = FrameCache<(CanvasKey, usize)>;

/// A pixel rectangle `[x0, x1) x [y0, y1)` on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PixRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl PixRect {
    fn area(&self) -> i64 {
        i64::from(self.x1 - self.x0) * i64::from(self.y1 - self.y0)
    }

    fn union(self, o: PixRect) -> PixRect {
        PixRect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    fn intersects(&self, o: &PixRect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
}

/// Where a layer can leave pixels: its rectangle turned by its rotation, plus a margin for
/// anti-aliasing and strokes, clipped to the canvas.
fn layer_bounds(layer: &PreparedLayer, canvas_w: i32, canvas_h: i32) -> PixRect {
    let (sin, cos) = layer.rotation.to_radians().sin_cos();
    let (hw, hh) = (layer.w / 2.0, layer.h / 2.0);
    let ex = hw * cos.abs() + hh * sin.abs();
    let ey = hw * sin.abs() + hh * cos.abs();
    let margin = 3.0 + layer.w.max(layer.h) * 0.01;
    let (cx, cy) = (layer.x + hw, layer.y + hh);
    PixRect {
        x0: ((cx - ex - margin).floor() as i32).clamp(0, canvas_w),
        y0: ((cy - ey - margin).floor() as i32).clamp(0, canvas_h),
        x1: ((cx + ex + margin).ceil() as i32).clamp(0, canvas_w),
        y1: ((cy + ey + margin).ceil() as i32).clamp(0, canvas_h),
    }
}

/// Copies `rect` from one pixmap to the same place in another of the same size.
fn copy_rect(from: &Pixmap, rect: PixRect, dst: &mut Pixmap) {
    let stride = from.width() as usize * 4;
    let row = (rect.x1 - rect.x0).max(0) as usize * 4;
    let sdata = from.data();
    let ddata = dst.data_mut();
    for y in rect.y0.max(0) as usize..rect.y1.max(0) as usize {
        let at = y * stride + rect.x0 as usize * 4;
        ddata[at..at + row].copy_from_slice(&sdata[at..at + row]);
    }
}

/// Clears `rect` in `dst` to transparent black `[0, 0, 0, 0]`.
fn clear_rect(rect: PixRect, dst: &mut Pixmap) {
    let stride = dst.width() as usize * 4;
    let row = (rect.x1 - rect.x0).max(0) as usize * 4;
    let ddata = dst.data_mut();
    for y in rect.y0.max(0) as usize..rect.y1.max(0) as usize {
        let at = y * stride + rect.x0 as usize * 4;
        ddata[at..at + row].fill(0);
    }
}

#[derive(Clone)]
enum OutputKind {
    Frame(Arc<EncodedImage>),
    Overlay(Arc<Vec<u8>>),
}

/// The last composited canvas and what each layer looked like in it.
struct Composite {
    backdrop_idx: usize,
    layer_keys: Vec<u64>,
    pm: Pixmap,
    output: OutputKind,
}

struct ImageLayerFrames {
    /// `(pixmap, start_time)` pairs for this layer. Non-empty.
    frames: Vec<(Pixmap, Duration)>,
    total_duration: Duration,
}

enum PreparedKind {
    Image(ImageLayerFrames),
    ImagePlaceholder {
        missing: bool,
    },
    Text {
        text: String,
        font_size: f32,
        color: Rgb,
        align: TextAlign,
    },
    Sensor {
        slot: Option<usize>,
        format: Option<String>,
        unit: Option<String>,
        font_size: f32,
        color: Rgb,
        align: TextAlign,
    },
    Ring {
        slot: Option<usize>,
        min: f32,
        max: f32,
        auto_scale: bool,
        card: bool,
        style: RingStyle,
        label: String,
        unit: Option<String>,
        fill: CanvasPaint,
        track: Rgb,
        thickness: f32,
        text: TextStyle,
    },
    Bar {
        slot: Option<usize>,
        min: f32,
        max: f32,
        auto_scale: bool,
        card: bool,
        style: BarStyle,
        label: String,
        unit: Option<String>,
        fill: CanvasPaint,
        track: Rgb,
        text: TextStyle,
    },
    Value {
        slot: Option<usize>,
        label: String,
        unit: Option<String>,
        text: TextStyle,
        accent: Option<Rgb>,
        accent_end: Option<Rgb>,
        card: bool,
    },
    Clock {
        format: ClockFormat,
        text: TextStyle,
        card: bool,
        accent: Option<CanvasPaint>,
    },
    Date {
        format: DateFormat,
        text: TextStyle,
    },
    Html {
        layer_idx: usize,
    },
}

#[derive(Clone)]
struct PreparedLayer {
    kind: Arc<PreparedKind>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rotation: f32,
    opacity: f32,
}

type OverlayCache = FrameCache<(CanvasKey, usize), Vec<u8>>;

#[derive(Clone, Copy)]
enum BackdropMode {
    Full,
    Still,
    Empty,
}

/// Draws and caches the frames of one custom canvas on one screen.
pub struct CanvasRenderer {
    info: DisplayInfo,
    params: CanvasParams,
    rotation: u16,
    sensors: Vec<String>,
    slot_decimals: Vec<u8>,
    needs_minute: bool,
    needs_second: bool,
    needs_date: bool,
    layers: Vec<PreparedLayer>,
    /// Delay of each timeline step (one entry of `Duration::ZERO` when static).
    timeline: Vec<Duration>,
    /// For each timeline step, the frame index to sample from each `PreparedLayer`.
    frame_indices: Vec<Vec<usize>>,
    backdrop: Backdrop,
    overlay_only: bool,
    overlay_max_bytes: Option<u32>,
    cache: CanvasCache,
    overlay_cache: OverlayCache,
    renders: usize,
    /// JPEG quality the last frame fitted the size limit with.
    quality: crate::QualityMemo,
    html_overlays: std::collections::HashMap<usize, Pixmap>,
    /// Bumped each time an HTML layer's bitmap is replaced.
    html_revs: std::collections::HashMap<usize, u64>,
    rev_counter: u64,
    /// Id of the bitmap each HTML layer shows, when the caller named it.
    html_ids: std::collections::HashMap<usize, u64>,
    /// The last composited canvas, so a frame only redraws what changed since it.
    last: Option<Composite>,
    /// Canvas-sized working pixmap for repainting part of `last`.
    scratch: Option<Pixmap>,
}

impl CanvasRenderer {
    pub fn new(info: &DisplayInfo, params: CanvasParams, rotation: u16) -> Result<Self> {
        check_args(info, rotation)?;
        let size = upright_size(info, rotation);
        Self::build(info, params, rotation, size, BackdropMode::Full, None)
    }

    /// Creates a canvas renderer that draws only the widget layers onto a transparent canvas
    /// (background color/image/video is excluded) and encodes transparent PNG overlays.
    pub fn new_overlay(
        info: &DisplayInfo,
        params: CanvasParams,
        rotation: u16,
        max_bytes: Option<u32>,
    ) -> Result<Self> {
        check_args(info, rotation)?;
        let size = upright_size(info, rotation);
        Self::build(info, params, rotation, size, BackdropMode::Empty, max_bytes)
    }

    fn build(
        info: &DisplayInfo,
        params: CanvasParams,
        rotation: u16,
        size: (u32, u32),
        backdrop_mode: BackdropMode,
        overlay_max_bytes: Option<u32>,
    ) -> Result<Self> {
        let still_only = !matches!(backdrop_mode, BackdropMode::Full);
        let interval =
            Duration::from_secs_f64(1.0 / f64::from(info.max_fps.clamp(1, MAX_CANVAS_FPS)));
        let mut sensors = Vec::new();
        let mut slot_decimals = Vec::new();
        let mut layers = Vec::new();

        let mut push_slot = |sensor: &str, decimals: u8| -> Option<usize> {
            let key = sensor.trim();
            if key.is_empty() {
                None
            } else {
                sensors.push(key.to_owned());
                slot_decimals.push(decimals.min(2));
                Some(sensors.len() - 1)
            }
        };

        for (layer_idx, layer) in params.layers.iter().enumerate() {
            if !layer.visible || layer.opacity <= 0.0 || layer.w < 1.0 || layer.h < 1.0 {
                continue;
            }
            let lw = (layer.w.round() as u32).clamp(1, 4096);
            let lh = (layer.h.round() as u32).clamp(1, 4096);
            let kind = match &layer.kind {
                CanvasLayerKind::Image { path, fit } => {
                    let trimmed = path.trim();
                    if trimmed.is_empty() {
                        if still_only {
                            PreparedKind::ImagePlaceholder { missing: false }
                        } else {
                            continue;
                        }
                    } else {
                        match load_image_layer(
                            Path::new(trimmed),
                            (lw, lh),
                            *fit,
                            interval,
                            still_only,
                        ) {
                            Ok(frames) => PreparedKind::Image(frames),
                            Err(_) if still_only => {
                                PreparedKind::ImagePlaceholder { missing: true }
                            }
                            Err(e) => return Err(e),
                        }
                    }
                }
                CanvasLayerKind::Text {
                    text,
                    font_size,
                    color,
                    align,
                } => PreparedKind::Text {
                    text: text.clone(),
                    font_size: *font_size,
                    color: *color,
                    align: *align,
                },
                CanvasLayerKind::Sensor {
                    sensor,
                    format,
                    unit,
                    font_size,
                    color,
                    align,
                } => PreparedKind::Sensor {
                    slot: push_slot(sensor, 0),
                    format: format.clone(),
                    unit: unit.clone(),
                    font_size: *font_size,
                    color: *color,
                    align: *align,
                },
                CanvasLayerKind::Ring {
                    source,
                    style,
                    label,
                    unit,
                    fill,
                    track,
                    thickness,
                    text,
                    card,
                } => PreparedKind::Ring {
                    slot: push_slot(&source.sensor, source.decimals),
                    min: source.min,
                    max: source.max,
                    auto_scale: source.auto_scale,
                    card: *card,
                    style: *style,
                    label: resolve_label(label.as_deref(), &source.sensor),
                    unit: clean_opt(unit.as_deref()),
                    fill: fill.clone(),
                    track: *track,
                    thickness: thickness.clamp(0.04, 0.3),
                    text: text.clone(),
                },
                CanvasLayerKind::Bar {
                    source,
                    style,
                    label,
                    unit,
                    fill,
                    track,
                    text,
                    card,
                } => PreparedKind::Bar {
                    slot: push_slot(&source.sensor, source.decimals),
                    min: source.min,
                    max: source.max,
                    auto_scale: source.auto_scale,
                    card: *card,
                    style: *style,
                    label: resolve_label(label.as_deref(), &source.sensor),
                    unit: clean_opt(unit.as_deref()),
                    fill: fill.clone(),
                    track: *track,
                    text: text.clone(),
                },
                CanvasLayerKind::Value {
                    source,
                    label,
                    unit,
                    text,
                    accent,
                    accent_end,
                    card,
                } => PreparedKind::Value {
                    slot: push_slot(&source.sensor, source.decimals),
                    label: resolve_label(label.as_deref(), &source.sensor),
                    unit: clean_opt(unit.as_deref()),
                    text: text.clone(),
                    accent: *accent,
                    accent_end: *accent_end,
                    card: *card,
                },
                CanvasLayerKind::Clock {
                    format,
                    text,
                    card,
                    accent,
                } => PreparedKind::Clock {
                    format: *format,
                    text: text.clone(),
                    card: *card,
                    accent: accent.clone(),
                },
                CanvasLayerKind::Date { format, text } => PreparedKind::Date {
                    format: *format,
                    text: text.clone(),
                },
                CanvasLayerKind::Html { .. } => PreparedKind::Html { layer_idx },
            };
            layers.push(PreparedLayer {
                kind: Arc::new(kind),
                x: layer.x,
                y: layer.y,
                w: layer.w,
                h: layer.h,
                rotation: layer.rotation,
                opacity: layer.opacity.clamp(0.0, 1.0),
            });
        }

        let overlay_only = matches!(backdrop_mode, BackdropMode::Empty);
        let backdrop = match backdrop_mode {
            BackdropMode::Empty => Backdrop::empty(size)?,
            BackdropMode::Still => {
                Backdrop::still(size, params.background.as_deref(), params.background_color)?
            }
            BackdropMode::Full => Backdrop::new(
                info,
                size,
                params.background.as_deref(),
                params.background_color,
            )?,
        };
        let (timeline, frame_indices) = build_timeline(&layers, &backdrop, interval);
        let needs_minute = params.needs_minute();
        let needs_second = params.needs_second();
        let needs_date = params.needs_date();

        Ok(Self {
            info: info.clone(),
            params,
            rotation,
            sensors,
            slot_decimals,
            needs_minute,
            needs_second,
            needs_date,
            layers,
            timeline,
            frame_indices,
            backdrop,
            overlay_only,
            overlay_max_bytes,
            cache: CanvasCache::new(GAUGE_CACHE_CAP),
            overlay_cache: OverlayCache::new(GAUGE_CACHE_CAP),
            renders: 0,
            quality: crate::QualityMemo::default(),
            html_overlays: std::collections::HashMap::new(),
            html_revs: std::collections::HashMap::new(),
            rev_counter: 0,
            html_ids: std::collections::HashMap::new(),
            last: None,
            scratch: None,
        })
    }

    /// Returns `(layer_idx, widget id, width, height)` for every visible HTML layer.
    pub fn html_layers(&self) -> Vec<(usize, String, u32, u32)> {
        self.params
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.visible)
            .filter_map(|(idx, l)| match &l.kind {
                CanvasLayerKind::Html { widget, .. } => Some((
                    idx,
                    widget.clone(),
                    (l.w.round().max(1.0)) as u32,
                    (l.h.round().max(1.0)) as u32,
                )),
                _ => None,
            })
            .collect()
    }

    pub fn params(&self) -> &CanvasParams {
        &self.params
    }

    /// Like [`Self::set_html_overlay`] for a bitmap named `id`: nothing happens (and `false` is
    /// returned) when the layer already shows the bitmap with that id.
    pub fn set_html_overlay_keyed(&mut self, layer_idx: usize, id: u64, rgba: &RgbaImage) -> bool {
        if self.html_ids.get(&layer_idx) == Some(&id) {
            return false;
        }
        self.set_html_overlay(layer_idx, rgba);
        self.html_ids.insert(layer_idx, id);
        true
    }

    /// Updates the pre-rendered RGBA image for an HTML layer and invalidates the frame cache.
    pub fn set_html_overlay(&mut self, layer_idx: usize, rgba: &RgbaImage) {
        self.html_ids.remove(&layer_idx);
        let (w, h) = rgba.dimensions();
        let Some(size) = tiny_skia::IntSize::from_wh(w, h) else {
            return;
        };
        let mut premul = Vec::with_capacity(rgba.as_raw().len());
        for px in rgba.pixels() {
            let a = u16::from(px[3]);
            premul.push(((u16::from(px[0]) * a) / 255) as u8);
            premul.push(((u16::from(px[1]) * a) / 255) as u8);
            premul.push(((u16::from(px[2]) * a) / 255) as u8);
            premul.push(px[3]);
        }
        if let Some(pm) = Pixmap::from_vec(premul, size) {
            self.html_overlays.insert(layer_idx, pm);
            self.rev_counter += 1;
            self.html_revs.insert(layer_idx, self.rev_counter);
            self.cache = CanvasCache::new(GAUGE_CACHE_CAP);
            self.overlay_cache = OverlayCache::new(GAUGE_CACHE_CAP);
        }
    }

    pub fn sensors(&self) -> &[String] {
        &self.sensors
    }

    pub fn slot_decimals(&self) -> &[u8] {
        &self.slot_decimals
    }

    pub fn needs_minute(&self) -> bool {
        self.needs_minute
    }

    pub fn needs_second(&self) -> bool {
        self.needs_second
    }

    pub fn needs_date(&self) -> bool {
        self.needs_date
    }

    pub fn frame_count(&self) -> usize {
        self.timeline.len()
    }

    pub fn frame_delay(&self, idx: usize) -> Duration {
        self.timeline[idx % self.timeline.len()]
    }

    pub fn frame_at(&mut self, key: &CanvasKey, idx: usize) -> Result<Arc<EncodedImage>> {
        let idx = idx % self.timeline.len();
        if let Some(hit) = self.cache.get(&(key.clone(), idx)) {
            return Ok(hit);
        }
        let OutputKind::Frame(frame) = self.render_incremental(key, idx, false)? else {
            unreachable!("frame_at requested full frame");
        };
        self.renders += 1;
        self.cache.put((key.clone(), idx), Arc::clone(&frame));
        Ok(frame)
    }

    /// Renders and caches a transparent PNG overlay (in the panel's native orientation) for `key`
    /// and timeline step `idx`.
    pub fn overlay_png_at(&mut self, key: &CanvasKey, idx: usize) -> Result<Arc<Vec<u8>>> {
        let idx = idx % self.timeline.len();
        if let Some(hit) = self.overlay_cache.get(&(key.clone(), idx)) {
            return Ok(hit);
        }
        let OutputKind::Overlay(png) = self.render_incremental(key, idx, true)? else {
            unreachable!("overlay_png_at requested overlay");
        };
        self.renders += 1;
        self.overlay_cache.put((key.clone(), idx), Arc::clone(&png));
        Ok(png)
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    fn render_pixmap(&self, key: &CanvasKey, idx: usize) -> Pixmap {
        let idx = idx % self.timeline.len();
        let indices = &self.frame_indices[idx];
        let mut pm = self.backdrop.frame(indices[self.layers.len()]).clone();
        for (layer_idx, layer) in self.layers.iter().enumerate() {
            let frame_idx = indices[layer_idx];
            draw_layer(&mut pm, layer, key, frame_idx, &self.html_overlays);
        }
        pm
    }

    /// What layer `i` looks like for `key`: equal values draw the same pixels.
    fn layer_key(&self, i: usize, key: &CanvasKey, frame_idx: usize) -> u64 {
        let mut h = DefaultHasher::new();
        match &*self.layers[i].kind {
            PreparedKind::Image(img) => (frame_idx % img.frames.len()).hash(&mut h),
            PreparedKind::ImagePlaceholder { missing } => missing.hash(&mut h),
            PreparedKind::Text { .. } => {}
            PreparedKind::Sensor { slot, .. }
            | PreparedKind::Ring { slot, .. }
            | PreparedKind::Bar { slot, .. }
            | PreparedKind::Value { slot, .. } => {
                slot.and_then(|s| key.slots.get(s)).hash(&mut h);
            }
            PreparedKind::Clock { .. } => (key.minute, key.second, key.date).hash(&mut h),
            PreparedKind::Date { .. } => key.date.hash(&mut h),
            PreparedKind::Html { layer_idx } => self.html_revs.get(layer_idx).hash(&mut h),
        }
        h.finish()
    }

    /// Draws `key` on top of the previous frame, repainting only the part of the canvas whose
    /// layers changed, then encodes once. Falls back to a full draw when most of the canvas
    /// changed or the background moved.
    fn render_incremental(
        &mut self,
        key: &CanvasKey,
        idx: usize,
        as_overlay: bool,
    ) -> Result<OutputKind> {
        let idx = idx % self.timeline.len();
        let indices = &self.frame_indices[idx];
        let backdrop_idx = indices[self.layers.len()];
        let layer_keys: Vec<u64> = (0..self.layers.len())
            .map(|i| self.layer_key(i, key, indices[i]))
            .collect();
        let canvas = self.backdrop.frame(backdrop_idx);
        let (cw, ch) = (canvas.width() as i32, canvas.height() as i32);
        let pm = match self.last.take() {
            Some(mut last)
                if last.backdrop_idx == backdrop_idx
                    && last.layer_keys.len() == layer_keys.len()
                    && matches!(
                        (&last.output, as_overlay),
                        (OutputKind::Overlay(_), true) | (OutputKind::Frame(_), false)
                    ) =>
            {
                let dirty = (0..layer_keys.len())
                    .filter(|&i| last.layer_keys[i] != layer_keys[i])
                    .map(|i| layer_bounds(&self.layers[i], cw, ch))
                    .reduce(PixRect::union);
                match dirty {
                    // A different key that draws the same pixels: nothing to repaint or encode.
                    None => {
                        let output = last.output.clone();
                        last.layer_keys = layer_keys;
                        self.last = Some(last);
                        return Ok(output);
                    }
                    Some(rect) if rect.area() * 2 <= i64::from(cw) * i64::from(ch) => {
                        self.repaint(&mut last.pm, rect, key, idx);
                        last.pm
                    }
                    Some(_) => self.render_pixmap(key, idx),
                }
            }
            _ => self.render_pixmap(key, idx),
        };
        let output = if as_overlay {
            OutputKind::Overlay(Arc::new(encode_overlay_png(
                &self.info,
                self.rotation,
                &pm,
                self.overlay_max_bytes,
            )?))
        } else {
            OutputKind::Frame(Arc::new(finish_frame(
                &self.info,
                self.rotation,
                &pm,
                &self.quality,
            )?))
        };
        self.last = Some(Composite {
            backdrop_idx,
            layer_keys,
            pm,
            output: output.clone(),
        });
        Ok(output)
    }

    /// Redraws `rect` of `pm` from the background up: every layer that touches it is drawn
    /// again, at its real position, on a scratch canvas that starts as the background there;
    /// only `rect` is copied back, so the pixels match a full draw exactly.
    fn repaint(&mut self, pm: &mut Pixmap, rect: PixRect, key: &CanvasKey, idx: usize) {
        let indices = &self.frame_indices[idx];
        let (cw, ch) = (pm.width(), pm.height());
        let mut scratch = match self.scratch.take() {
            Some(s) if (s.width(), s.height()) == (cw, ch) => s,
            _ => match Pixmap::new(cw, ch) {
                Some(s) => s,
                None => return,
            },
        };
        if self.overlay_only {
            clear_rect(rect, &mut scratch);
        } else {
            copy_rect(
                self.backdrop.frame(indices[self.layers.len()]),
                rect,
                &mut scratch,
            );
        }
        for (i, layer) in self.layers.iter().enumerate() {
            if layer_bounds(layer, cw as i32, ch as i32).intersects(&rect) {
                draw_layer(&mut scratch, layer, key, indices[i], &self.html_overlays);
            }
        }
        copy_rect(&scratch, rect, pm);
        self.scratch = Some(scratch);
    }

    fn render_uncached(&self, key: &CanvasKey, idx: usize) -> Result<EncodedImage> {
        let pm = self.render_pixmap(key, idx);
        finish_frame(&self.info, self.rotation, &pm, &self.quality)
    }
}

/// Renders only the static background (solid color or dimmed image) of a canvas for two-layer
/// displays.
pub fn render_canvas_background_still(
    info: &DisplayInfo,
    background_color: Rgb,
    background: Option<&Path>,
    rotation: u16,
) -> Result<EncodedImage> {
    check_args(info, rotation)?;
    let size = upright_size(info, rotation);
    let backdrop = Backdrop::still(size, background, background_color)?;
    finish_frame(
        info,
        rotation,
        backdrop.frame(0),
        &crate::QualityMemo::default(),
    )
}

/// One-shot transparent PNG overlay render without cache (used by tests).
pub fn render_canvas_overlay_png(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    readings: &[Option<(f32, SensorUnit)>],
    max_bytes: Option<u32>,
) -> Result<Vec<u8>> {
    let decimals = params.slot_decimals();
    let slots = readings
        .iter()
        .enumerate()
        .map(|(i, r)| GaugeKey::from_reading_decimals(*r, decimals.get(i).copied().unwrap_or(0)))
        .collect();
    let r = CanvasRenderer::new_overlay(info, params.clone(), rotation, max_bytes)?;
    let pm = r.render_pixmap(&CanvasKey::new(slots), 0);
    encode_overlay_png(info, rotation, &pm, max_bytes)
}

fn resolve_label(label: Option<&str>, sensor: &str) -> String {
    match label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(l) => l.to_owned(),
        None => default_gauge_label(sensor),
    }
}

fn clean_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// One-shot render without cache (also used by tests).
pub fn render_canvas(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    readings: &[Option<(f32, SensorUnit)>],
) -> Result<EncodedImage> {
    let decimals = params.slot_decimals();
    let slots = readings
        .iter()
        .enumerate()
        .map(|(i, r)| GaugeKey::from_reading_decimals(*r, decimals.get(i).copied().unwrap_or(0)))
        .collect();
    CanvasRenderer::new(info, params.clone(), rotation)?.render_uncached(&CanvasKey::new(slots), 0)
}

/// Small upright JPEG of a canvas as the viewer sees it.
pub fn preview_canvas_jpeg(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    key: &CanvasKey,
    max_edge: u32,
    html_overlays: &[(usize, RgbaImage)],
) -> Result<Vec<u8>> {
    preview_canvas_jpeg_with_bg(info, params, rotation, key, max_edge, html_overlays, None)
}

/// Small upright JPEG of a canvas using an optional pre-decoded RGB still background (e.g. a
/// video file's first frame).
pub fn preview_canvas_jpeg_with_bg(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    key: &CanvasKey,
    max_edge: u32,
    html_overlays: &[(usize, RgbaImage)],
    bg_rgb: Option<image::RgbImage>,
) -> Result<Vec<u8>> {
    let pm = render_preview_pixmap(info, params, rotation, key, html_overlays, bg_rgb)?;
    upright_jpeg(&pm, max_edge)
}

/// Lossless upright PNG of a canvas as the viewer sees it (at native size, or downscaled with
/// `Lanczos3` when `max_edge` is smaller than the screen's native resolution).
pub fn preview_canvas_png(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    key: &CanvasKey,
    max_edge: Option<u32>,
    html_overlays: &[(usize, RgbaImage)],
    bg_rgb: Option<image::RgbImage>,
) -> Result<Vec<u8>> {
    let pm = render_preview_pixmap(info, params, rotation, key, html_overlays, bg_rgb)?;
    upright_png(&pm, max_edge)
}

fn render_preview_pixmap(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    key: &CanvasKey,
    html_overlays: &[(usize, RgbaImage)],
    bg_rgb: Option<image::RgbImage>,
) -> Result<Pixmap> {
    check_args(info, rotation)?;
    let size = upright_size(info, rotation);
    let mut renderer = if let Some(rgb) = bg_rgb {
        let mut r = CanvasRenderer::build(
            info,
            params.clone(),
            rotation,
            size,
            BackdropMode::Empty,
            None,
        )?;
        r.backdrop = Backdrop::still_rgb(size, rgb)?;
        r
    } else {
        CanvasRenderer::build(
            info,
            params.clone(),
            rotation,
            size,
            BackdropMode::Still,
            None,
        )?
    };
    for (idx, rgba) in html_overlays {
        renderer.set_html_overlay(*idx, rgba);
    }
    Ok(renderer.render_pixmap(key, 0))
}

fn layer_transform(x: f32, y: f32, w: f32, h: f32, rotation: f32) -> Transform {
    if rotation.abs() > f32::EPSILON {
        let cx = x + w / 2.0;
        let cy = y + h / 2.0;
        Transform::from_translate(x, y).post_rotate_at(rotation, cx, cy)
    } else {
        Transform::from_translate(x, y)
    }
}

fn draw_widget_scaled(
    dst: &mut Pixmap,
    layer: &PreparedLayer,
    ref_size: (u32, u32),
    draw_fn: impl FnOnce(&mut Pixmap),
) {
    let Some(mut ref_pm) = Pixmap::new(ref_size.0, ref_size.1) else {
        return;
    };
    draw_fn(&mut ref_pm);

    let (rw, rh) = (ref_size.0 as f32, ref_size.1 as f32);
    let scale = (layer.w / rw).min(layer.h / rh).max(1e-3);
    let ox = layer.x + (layer.w - rw * scale) / 2.0;
    let oy = layer.y + (layer.h - rh * scale) / 2.0;
    let mut tf = Transform::from_scale(scale, scale).post_translate(ox, oy);
    if layer.rotation.abs() > f32::EPSILON {
        tf = tf.post_rotate_at(
            layer.rotation,
            layer.x + layer.w / 2.0,
            layer.y + layer.h / 2.0,
        );
    }
    let paint = PixmapPaint {
        opacity: layer.opacity,
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(0, 0, ref_pm.as_ref(), &paint, tf, None);
}

fn paint_endpoints(paint: &CanvasPaint) -> (Rgb, Rgb) {
    match paint {
        CanvasPaint::Solid { color } => (*color, *color),
        CanvasPaint::Gradient { from, to } => (*from, *to),
    }
}

fn slot_fraction(key: GaugeKey, min: f32, max: f32, auto_scale: bool) -> Option<f32> {
    let v = key.numeric_value()?;
    let (min, max) = if auto_scale {
        (0.0, key.default_max())
    } else {
        (min, max)
    };
    Some(((v - min) / (max - min)).clamp(0.0, 1.0))
}

/// Draws a widget at the layer's own pixel size (no reference-size scaling): straight onto the
/// canvas when it is upright and opaque, otherwise on a layer-sized pixmap that is composited.
fn draw_native(pm: &mut Pixmap, layer: &PreparedLayer, f: impl FnOnce(&mut Pixmap, f32, f32)) {
    if layer.rotation.abs() <= f32::EPSILON && layer.opacity >= 1.0 {
        f(pm, layer.x, layer.y);
        return;
    }
    let lw = (layer.w.round() as u32).clamp(1, 4096);
    let lh = (layer.h.round() as u32).clamp(1, 4096);
    let Some(mut tmp) = Pixmap::new(lw, lh) else {
        return;
    };
    f(&mut tmp, 0.0, 0.0);
    let paint = PixmapPaint {
        opacity: layer.opacity,
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    pm.draw_pixmap(
        0,
        0,
        tmp.as_ref(),
        &paint,
        layer_transform(layer.x, layer.y, layer.w, layer.h, layer.rotation),
        None,
    );
}

fn card_widget(
    kind: PanelWidgetKind,
    label: &str,
    sublabel: Option<&str>,
    accent: Rgb,
    end: Rgb,
) -> Widget {
    Widget {
        kind,
        slot: None,
        label: label.to_owned(),
        sublabel: sublabel.map(str::to_owned),
        scale: None,
        accent,
        end,
    }
}

fn draw_layer(
    pm: &mut Pixmap,
    layer: &PreparedLayer,
    key: &CanvasKey,
    frame_idx: usize,
    html_overlays: &std::collections::HashMap<usize, Pixmap>,
) {
    let paint = PixmapPaint {
        opacity: layer.opacity,
        ..PixmapPaint::default()
    };
    let transform = layer_transform(layer.x, layer.y, layer.w, layer.h, layer.rotation);

    match &*layer.kind {
        PreparedKind::Image(img) => {
            let (src, _) = &img.frames[frame_idx % img.frames.len()];
            pm.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
        }
        PreparedKind::ImagePlaceholder { missing } => {
            let (w, h) = (layer.w, layer.h);
            let missing = *missing;
            draw_native(pm, layer, |pm, ox, oy| {
                draw_image_placeholder(pm, ox, oy, w, h, missing);
            });
        }
        PreparedKind::Text {
            text,
            font_size,
            color: c,
            align,
        } => {
            draw_text_layer(
                pm, text, layer.w, layer.h, *font_size, *c, *align, paint, transform,
            );
        }
        PreparedKind::Sensor {
            slot,
            format,
            unit,
            font_size,
            color: c,
            align,
        } => {
            let reading = slot
                .and_then(|s| key.slots.get(s).copied())
                .unwrap_or(GaugeKey::NONE);
            let text = format_sensor_text(reading, format.as_deref(), unit.as_deref());
            draw_text_layer(
                pm, &text, layer.w, layer.h, *font_size, *c, *align, paint, transform,
            );
        }
        PreparedKind::Ring {
            slot,
            min,
            max,
            auto_scale,
            card,
            style,
            label,
            unit,
            fill,
            track,
            thickness,
            text,
        } => {
            let reading = slot
                .and_then(|s| key.slots.get(s).copied())
                .unwrap_or(GaugeKey::NONE);
            let (from, to) = paint_endpoints(fill);
            let frac = slot_fraction(reading, *min, *max, *auto_scale);
            let (w, h) = (layer.w, layer.h);
            draw_native(pm, layer, |pm, ox, oy| {
                if *card {
                    plate(pm, ox, oy, w, h, w.min(h) * 0.10);
                    let wd = card_widget(PanelWidgetKind::Ring, label, unit.as_deref(), from, to);
                    let c = Card { x: ox, y: oy, w, h };
                    draw_card_ring(pm, &c, &wd, frac, reading);
                } else if *style == RingStyle::Minimal {
                    draw_minimal_at(
                        pm,
                        ox + w / 2.0,
                        oy + h / 2.0,
                        w.min(h),
                        reading,
                        frac,
                        label,
                        text.color,
                        from,
                        to,
                    );
                } else {
                    draw_ring_custom(
                        pm,
                        ox + w / 2.0,
                        oy + h / 2.0,
                        w.min(h) / 2.0,
                        frac,
                        RingCustom {
                            style: *style,
                            accent: from,
                            end: to,
                            track: *track,
                            text: text.color,
                            thickness: *thickness,
                            font: text.font,
                            bold: text.bold,
                            label,
                            sublabel: unit.as_deref(),
                        },
                        reading,
                    );
                }
            });
        }
        PreparedKind::Bar {
            slot,
            min,
            max,
            auto_scale,
            card,
            style,
            label,
            unit,
            fill,
            track,
            text,
        } => {
            let reading = slot
                .and_then(|s| key.slots.get(s).copied())
                .unwrap_or(GaugeKey::NONE);
            let (from, to) = paint_endpoints(fill);
            let frac = slot_fraction(reading, *min, *max, *auto_scale);
            if *card {
                let (w, h) = (layer.w, layer.h);
                draw_native(pm, layer, |pm, ox, oy| {
                    plate(pm, ox, oy, w, h, w.min(h) * 0.10);
                    let wd = card_widget(PanelWidgetKind::Bar, label, unit.as_deref(), from, to);
                    draw_bar(pm, &Card { x: ox, y: oy, w, h }, &wd, frac, reading);
                });
                return;
            }
            let ref_size = match style {
                BarStyle::Stacked => REF_BAR_STACKED,
                BarStyle::Inline => REF_BAR_INLINE,
            };
            draw_widget_scaled(pm, layer, ref_size, |ref_pm| {
                draw_bar_widget(
                    ref_pm,
                    *style,
                    label,
                    unit.as_deref(),
                    reading,
                    frac,
                    from,
                    to,
                    *track,
                    text,
                );
            });
        }
        PreparedKind::Value {
            slot,
            label,
            unit,
            text,
            accent,
            accent_end,
            card,
        } => {
            let reading = slot
                .and_then(|s| key.slots.get(s).copied())
                .unwrap_or(GaugeKey::NONE);
            if *card {
                let (w, h) = (layer.w, layer.h);
                let acc = accent.unwrap_or(Rgb::new(0x00, 0xe5, 0xff));
                let end = accent_end.unwrap_or_else(|| derive_end(acc));
                draw_native(pm, layer, |pm, ox, oy| {
                    plate(pm, ox, oy, w, h, w.min(h) * 0.10);
                    let wd = card_widget(PanelWidgetKind::Value, label, unit.as_deref(), acc, end);
                    draw_value(pm, &Card { x: ox, y: oy, w, h }, &wd, reading);
                });
                return;
            }
            draw_widget_scaled(pm, layer, REF_VALUE, |ref_pm| {
                draw_value_widget(ref_pm, label, unit.as_deref(), reading, text, *accent);
            });
        }
        PreparedKind::Clock {
            format,
            text,
            card,
            accent,
        } => {
            let minute = key.minute.unwrap_or(0);
            let second = key.second.unwrap_or(0);
            if *card {
                let (w, h) = (layer.w, layer.h);
                let (from, to) = accent.as_ref().map_or_else(
                    || {
                        let a = Rgb::new(0x00, 0xe5, 0xff);
                        (a, derive_end(a))
                    },
                    paint_endpoints,
                );
                let date = key.date.unwrap_or(0);
                draw_native(pm, layer, |pm, ox, oy| {
                    plate(pm, ox, oy, w, h, w.min(h) * 0.10);
                    let wd = card_widget(PanelWidgetKind::Clock, "", None, from, to);
                    draw_clock(pm, &Card { x: ox, y: oy, w, h }, &wd, minute, date);
                });
                return;
            }
            draw_widget_scaled(pm, layer, REF_CLOCK, |ref_pm| {
                draw_clock_widget(ref_pm, minute, second, *format, text);
            });
        }
        PreparedKind::Date { format, text } => {
            let date = key.date.unwrap_or(20260101);
            draw_widget_scaled(pm, layer, REF_DATE, |ref_pm| {
                draw_date_widget(ref_pm, date, *format, text);
            });
        }
        PreparedKind::Html { layer_idx } => {
            if let Some(overlay) = html_overlays.get(layer_idx) {
                let ow = overlay.width().max(1) as f32;
                let oh = overlay.height().max(1) as f32;
                let mut tf = tiny_skia::Transform::from_scale(layer.w / ow, layer.h / oh);
                if layer.rotation.abs() > 1e-4 {
                    tf = tf.post_rotate_at(layer.rotation, layer.w / 2.0, layer.h / 2.0);
                }
                tf = tf.post_translate(layer.x, layer.y);
                pm.draw_pixmap(0, 0, overlay.as_ref(), &paint, tf, None);
            } else {
                let (w, h) = (layer.w, layer.h);
                draw_native(pm, layer, |pm, ox, oy| {
                    draw_html_placeholder(pm, ox, oy, w, h);
                });
            }
        }
    }
}

fn draw_placeholder_frame(pm: &mut Pixmap, ox: f32, oy: f32, w: f32, h: f32, border_rgba: [u8; 4]) {
    let min_dim = w.min(h);
    let r = (min_dim * 0.08).clamp(2.0, 14.0);
    if let Some(rect) =
        tiny_skia::Rect::from_xywh(ox + 1.0, oy + 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0))
    {
        let mut pb = tiny_skia::PathBuilder::new();
        let (x0, y0, x1, y1) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        let r = r.min((x1 - x0) * 0.45).min((y1 - y0) * 0.45);
        pb.move_to(x0 + r, y0);
        pb.line_to(x1 - r, y0);
        pb.quad_to(x1, y0, x1, y0 + r);
        pb.line_to(x1, y1 - r);
        pb.quad_to(x1, y1, x1 - r, y1);
        pb.line_to(x0 + r, y1);
        pb.quad_to(x0, y1, x0, y1 - r);
        pb.line_to(x0, y0 + r);
        pb.quad_to(x0, y0, x0 + r, y0);
        pb.close();
        if let Some(path) = pb.finish() {
            let mut fill = tiny_skia::Paint::default();
            fill.set_color_rgba8(0x14, 0x18, 0x22, 230);
            fill.anti_alias = true;
            pm.fill_path(
                &path,
                &fill,
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );

            let mut stroke = tiny_skia::Paint::default();
            stroke.set_color_rgba8(
                border_rgba[0],
                border_rgba[1],
                border_rgba[2],
                border_rgba[3],
            );
            stroke.anti_alias = true;
            let sk = tiny_skia::Stroke {
                width: (min_dim * 0.015).clamp(1.5, 3.0),
                ..tiny_skia::Stroke::default()
            };
            pm.stroke_path(&path, &stroke, &sk, Transform::identity(), None);
        }
    }
}

fn draw_image_placeholder(pm: &mut Pixmap, ox: f32, oy: f32, w: f32, h: f32, missing: bool) {
    let border = if missing {
        [0xef, 0x44, 0x44, 255]
    } else {
        [0x47, 0x55, 0x69, 255]
    };
    draw_placeholder_frame(pm, ox, oy, w, h, border);
    let title = if missing { "MISSING" } else { "IMAGE" };
    let cx = ox + w * 0.5;
    let cy = oy + h * 0.5;
    let title_px = font::fit_px(title, (h * 0.22).clamp(9.0, 22.0), w * 0.8, true);
    let col = if missing {
        Rgb::new(0xf8, 0x71, 0x71)
    } else {
        Rgb::new(0x94, 0xa3, 0xb8)
    };
    font::draw_text_centered(pm, title, cx, cy, title_px, color(col, 255), true);
}

fn draw_html_placeholder(pm: &mut Pixmap, ox: f32, oy: f32, w: f32, h: f32) {
    draw_placeholder_frame(pm, ox, oy, w, h, [0x47, 0x55, 0x69, 255]);
    let cx = ox + w * 0.5;
    let cy = oy + h * 0.5;
    if w >= 120.0 && h >= 64.0 {
        let title_px = font::fit_px("HTML", (h * 0.22).clamp(12.0, 28.0), w * 0.8, true);
        let sub_px = font::fit_px(
            "Engine required",
            (h * 0.14).clamp(10.0, 18.0),
            w * 0.84,
            false,
        );
        font::draw_text_centered(
            pm,
            "HTML",
            cx,
            cy - sub_px * 0.75,
            title_px,
            color(Rgb::new(0x94, 0xa3, 0xb8), 255),
            true,
        );
        font::draw_text_centered(
            pm,
            "Engine required",
            cx,
            cy + title_px * 0.65,
            sub_px,
            color(Rgb::new(0x64, 0x74, 0x8b), 255),
            false,
        );
    } else {
        let title_px = font::fit_px("HTML", (h * 0.35).clamp(9.0, 24.0), w * 0.8, true);
        font::draw_text_centered(
            pm,
            "HTML",
            cx,
            cy,
            title_px,
            color(Rgb::new(0x94, 0xa3, 0xb8), 255),
            true,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_bar_widget(
    pm: &mut Pixmap,
    style: BarStyle,
    label: &str,
    unit_override: Option<&str>,
    key: GaugeKey,
    frac: Option<f32>,
    from: Rgb,
    to: Rgb,
    track: Rgb,
    text: &TextStyle,
) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let val_str = format_widget_value(key, unit_override);
    match style {
        BarStyle::Stacked => {
            let pad = 10.0;
            font::draw_text_aligned_family(
                pm,
                label,
                pad,
                4.0,
                w * 0.55,
                22.0,
                16.0,
                color(text.color, 210),
                text.font,
                true,
                TextAlign::Left,
            );
            font::draw_text_tabular_aligned(
                pm,
                &val_str,
                w * 0.45,
                4.0,
                w * 0.55 - pad,
                22.0,
                18.0,
                color(text.color, 255),
                text.font,
                text.bold,
                TextAlign::Right,
            );
            let th = 14.0;
            let cy = h - 16.0;
            let (x0, x1) = (pad, w - pad);
            pill(pm, x0, x1, cy, th, track, track, 1.0);
            if let Some(f) = frac.filter(|f| *f > 0.0) {
                pill(
                    pm,
                    x0,
                    (x0 + (x1 - x0) * f).max(x0 + th),
                    cy,
                    th,
                    from,
                    to,
                    1.0,
                );
            }
        }
        BarStyle::Inline => {
            let pad = 10.0;
            let label_w = 108.0;
            let val_w = 96.0;
            font::draw_text_aligned_family(
                pm,
                label,
                pad,
                0.0,
                label_w,
                h,
                font::fit_px_family(label, 18.0, label_w, text.font, true),
                color(text.color, 220),
                text.font,
                true,
                TextAlign::Left,
            );
            let x0 = pad + label_w + 8.0;
            let x1 = w - pad - val_w - 8.0;
            let th = 14.0;
            let cy = h / 2.0;
            pill(pm, x0, x1, cy, th, track, track, 1.0);
            if let Some(f) = frac.filter(|f| *f > 0.0) {
                pill(
                    pm,
                    x0,
                    (x0 + (x1 - x0) * f).max(x0 + th),
                    cy,
                    th,
                    from,
                    to,
                    1.0,
                );
            }
            font::draw_text_tabular_aligned(
                pm,
                &val_str,
                w - pad - val_w,
                0.0,
                val_w,
                h,
                font::fit_px_family(&val_str, 18.0, val_w, text.font, text.bold),
                color(text.color, 255),
                text.font,
                text.bold,
                TextAlign::Right,
            );
        }
    }
}

fn draw_value_widget(
    pm: &mut Pixmap,
    label: &str,
    unit_override: Option<&str>,
    key: GaugeKey,
    text: &TextStyle,
    accent: Option<Rgb>,
) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let inner = w * 0.88;
    let cx = w / 2.0;
    font::draw_text_centered_family(
        pm,
        label,
        cx,
        h * 0.18,
        font::fit_px_family(label, 18.0, inner, text.font, true),
        color(text.color, 190),
        text.font,
        true,
    );
    let num = key.formatted_number();
    let val_color = accent.unwrap_or(text.color);
    font::draw_text_tabular_centered(
        pm,
        &num,
        cx,
        h * 0.54,
        font::fit_px_family(&num, 48.0, inner, text.font, text.bold),
        color(val_color, 255),
        text.font,
        text.bold,
    );
    let unit = unit_override.unwrap_or_else(|| {
        let u = key.unit_text();
        if u.is_empty() {
            auto_sublabel(key)
        } else {
            u
        }
    });
    font::draw_text_centered_family(
        pm,
        unit,
        cx,
        h * 0.86,
        font::fit_px_family(unit, 15.0, inner, text.font, false),
        color(text.color, 165),
        text.font,
        false,
    );
}

fn draw_clock_widget(
    pm: &mut Pixmap,
    minute: u16,
    second: u8,
    format: ClockFormat,
    text: &TextStyle,
) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let hr24 = (minute / 60) % 24;
    let min = minute % 60;
    let s = match format {
        ClockFormat::HhMm => format!("{hr24:02}:{min:02}"),
        ClockFormat::HhMmSs => format!("{hr24:02}:{min:02}:{:02}", second % 60),
        ClockFormat::H12Mm => {
            let suffix = if hr24 >= 12 { "PM" } else { "AM" };
            let hr12 = match hr24 % 12 {
                0 => 12,
                x => x,
            };
            format!("{hr12:02}:{min:02} {suffix}")
        }
    };
    let px = font::fit_px_family(&s, h * 0.62, w * 0.92, text.font, text.bold);
    font::draw_text_tabular_centered(
        pm,
        &s,
        w / 2.0,
        h / 2.0,
        px,
        color(text.color, 255),
        text.font,
        text.bold,
    );
}

fn draw_date_widget(pm: &mut Pixmap, date: u32, format: DateFormat, text: &TextStyle) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let Some((y, m, d, wd)) = date_parts(date) else {
        return;
    };
    let s = match format {
        DateFormat::Iso => format!("{y:04}-{m:02}-{d:02}"),
        DateFormat::Dots => format!("{y:04}.{m:02}.{d:02}"),
        DateFormat::Weekday => WEEKDAYS[wd].to_owned(),
        DateFormat::Long => format!("{} {y:04}-{m:02}-{d:02}", WEEKDAYS[wd]),
    };
    let px = font::fit_px_family(&s, h * 0.56, w * 0.92, text.font, text.bold);
    font::draw_text_tabular_centered(
        pm,
        &s,
        w / 2.0,
        h / 2.0,
        px,
        color(text.color, 255),
        text.font,
        text.bold,
    );
}

fn format_widget_value(key: GaugeKey, unit_override: Option<&str>) -> String {
    if key.bucket.is_none() {
        return "--".to_owned();
    }
    match unit_override {
        Some(u) => format!("{}{u}", key.formatted_number()),
        None => value_text(key),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_layer(
    dst: &mut Pixmap,
    text: &str,
    w: f32,
    h: f32,
    font_size: f32,
    c: Rgb,
    align: TextAlign,
    paint: PixmapPaint,
    transform: Transform,
) {
    if text.is_empty() {
        return;
    }
    let lw = (w.round() as u32).clamp(1, 4096);
    let lh = (h.round() as u32).clamp(1, 4096);
    let Some(mut layer_pm) = Pixmap::new(lw, lh) else {
        return;
    };
    font::draw_text_aligned(
        &mut layer_pm,
        text,
        0.0,
        0.0,
        lw as f32,
        lh as f32,
        font_size.max(6.0),
        color(c, 255),
        true,
        align,
    );
    dst.draw_pixmap(0, 0, layer_pm.as_ref(), &paint, transform, None);
}

fn format_sensor_text(key: GaugeKey, format: Option<&str>, unit_override: Option<&str>) -> String {
    let val = key.formatted_number();
    let unit = match unit_override.map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => u,
        None => key.unit_text(),
    };
    match format.map(str::trim).filter(|f| !f.is_empty()) {
        Some(fmt) => fmt.replace("{value}", &val).replace("{unit}", unit),
        None => {
            if unit.is_empty() {
                val
            } else {
                format!("{val}{unit}")
            }
        }
    }
}

fn rgba_to_pixmap(img: &RgbaImage) -> Result<Pixmap> {
    let (w, h) = img.dimensions();
    let mut pm =
        Pixmap::new(w, h).ok_or_else(|| RenderError::Invalid("layer has no size".into()))?;
    let data = pm.data_mut();
    for (i, px) in img.pixels().enumerate() {
        let [r, g, b, a] = px.0;
        let af = f32::from(a) / 255.0;
        data[i * 4] = (f32::from(r) * af).round() as u8;
        data[i * 4 + 1] = (f32::from(g) * af).round() as u8;
        data[i * 4 + 2] = (f32::from(b) * af).round() as u8;
        data[i * 4 + 3] = a;
    }
    Ok(pm)
}

fn load_image_layer(
    path: &Path,
    size: (u32, u32),
    fit: FitMode,
    interval: Duration,
    still_only: bool,
) -> Result<ImageLayerFrames> {
    let mut source = open_rgba_source(path)?;
    let (first, d0) = source
        .next()
        .ok_or_else(|| RenderError::Decode("image has no frames".into()))??;

    let norm = |d: Duration| {
        if d < MIN_GIF_DELAY {
            DEFAULT_GIF_DELAY
        } else {
            d
        }
    };

    if still_only {
        let fitted = fit_rgba_image(first, size.0, size.1, fit, FilterType::Lanczos3);
        return Ok(ImageLayerFrames {
            frames: vec![(rgba_to_pixmap(&fitted)?, Duration::ZERO)],
            total_duration: Duration::ZERO,
        });
    }

    let mut delays = vec![norm(d0)];
    for item in source {
        delays.push(norm(item?.1));
    }

    if delays.len() == 1 {
        let fitted = fit_rgba_image(first, size.0, size.1, fit, FilterType::Lanczos3);
        return Ok(ImageLayerFrames {
            frames: vec![(rgba_to_pixmap(&fitted)?, Duration::ZERO)],
            total_duration: Duration::ZERO,
        });
    }

    let mut starts = Vec::with_capacity(delays.len());
    let mut t = Duration::ZERO;
    for d in &delays {
        starts.push(t);
        t += *d;
    }
    let total = t;

    let mut keep = vec![0usize];
    for (i, s) in starts.iter().enumerate().skip(1) {
        if *s + Duration::from_millis(1) >= starts[*keep.last().unwrap_or(&0)] + interval {
            keep.push(i);
        }
    }
    if keep.len() > MAX_BACKGROUND_FRAMES {
        keep = (0..MAX_BACKGROUND_FRAMES)
            .map(|k| keep[k * keep.len() / MAX_BACKGROUND_FRAMES])
            .collect();
    }
    if keep.len() == 1 {
        let fitted = fit_rgba_image(first, size.0, size.1, fit, FilterType::Lanczos3);
        return Ok(ImageLayerFrames {
            frames: vec![(rgba_to_pixmap(&fitted)?, Duration::ZERO)],
            total_duration: Duration::ZERO,
        });
    }

    let mut frames = Vec::with_capacity(keep.len());
    let mut next = 0usize;
    for (i, item) in open_rgba_source(path)?.enumerate() {
        if next >= keep.len() {
            break;
        }
        let (img, _) = item?;
        if i == keep[next] {
            let fitted = fit_rgba_image(img, size.0, size.1, fit, FilterType::Triangle);
            frames.push((rgba_to_pixmap(&fitted)?, starts[i]));
            next += 1;
        }
    }

    Ok(ImageLayerFrames {
        frames,
        total_duration: total,
    })
}

/// One animated source on the timeline: an image layer or the background.
struct Anim {
    /// Index into a timeline row (`layers.len()` is the background).
    slot: usize,
    /// Start of every kept frame.
    starts: Vec<Duration>,
    total: Duration,
}

fn build_timeline(
    layers: &[PreparedLayer],
    backdrop: &Backdrop,
    interval: Duration,
) -> (Vec<Duration>, Vec<Vec<usize>>) {
    let mut animated: Vec<Anim> = layers
        .iter()
        .enumerate()
        .filter_map(|(i, l)| match &*l.kind {
            PreparedKind::Image(img) if img.frames.len() > 1 => Some(Anim {
                slot: i,
                starts: img.frames.iter().map(|f| f.1).collect(),
                total: img.total_duration,
            }),
            _ => None,
        })
        .collect();
    if backdrop.len() > 1 {
        let mut starts = Vec::with_capacity(backdrop.len());
        let mut t = Duration::ZERO;
        for f in 0..backdrop.len() {
            starts.push(t);
            t += backdrop.delay(f);
        }
        animated.push(Anim {
            slot: layers.len(),
            starts,
            total: t,
        });
    }
    let row_len = layers.len() + 1;

    if animated.is_empty() {
        return (vec![Duration::ZERO], vec![vec![0; row_len]]);
    }

    if animated.len() == 1 {
        let a = &animated[0];
        let n = a.starts.len();
        let mut delays = Vec::with_capacity(n);
        let mut indices = Vec::with_capacity(n);
        for f in 0..n {
            let start = a.starts[f];
            let end = a.starts.get(f + 1).copied().unwrap_or(a.total);
            delays.push(end.saturating_sub(start).max(interval));
            let mut row = vec![0; row_len];
            row[a.slot] = f;
            indices.push(row);
        }
        return (delays, indices);
    }

    let max_dur = animated
        .iter()
        .map(|a| a.total.as_secs_f64())
        .fold(0.0f64, f64::max)
        .min(MAX_TIMELINE_SECS);
    let step_secs = interval.as_secs_f64().max(0.02);
    let count = ((max_dur / step_secs).round() as usize).clamp(1, MAX_TIMELINE_FRAMES);
    let step = Duration::from_secs_f64(step_secs);

    let mut delays = Vec::with_capacity(count);
    let mut indices = Vec::with_capacity(count);
    for t_idx in 0..count {
        let t_ms = (step * t_idx as u32).as_millis();
        let mut row = vec![0; row_len];
        for a in &animated {
            let total_ms = a.total.as_millis().max(1);
            let local_ms = t_ms % total_ms;
            let frame_idx = a
                .starts
                .partition_point(|start| start.as_millis() <= local_ms)
                .saturating_sub(1);
            row[a.slot] = frame_idx;
        }
        delays.push(step);
        indices.push(row);
    }
    (delays, indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba};
    use std::fs::File;
    use zerorgb_core::display::{DisplayShape, ImageFormat};

    struct TestDir(std::path::PathBuf);
    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("zerorgb_canvas_test_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_info(w: u32, h: u32) -> DisplayInfo {
        DisplayInfo {
            id: "lcd".into(),
            name: "LCD".into(),
            width: w,
            height: h,
            shape: DisplayShape::Rect,
            format: ImageFormat::Rgb888,
            max_fps: 20,
            max_bytes: None,
            has_brightness: false,
            keepalive_ms: None,
            rotation_offset: 0,
            layers: None,
        }
    }

    fn pixel_at(img: &EncodedImage, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * img.width as usize + x as usize) * 3;
        [img.data[i], img.data[i + 1], img.data[i + 2]]
    }

    fn non_black_bounds(img: &EncodedImage) -> Option<(u32, u32, u32, u32)> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
        let mut any = false;
        for y in 0..img.height {
            for x in 0..img.width {
                if pixel_at(img, x, y) != [0, 0, 0] {
                    any = true;
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        any.then_some((x0, y0, x1, y1))
    }

    #[test]
    fn layer_order_bottom_to_top() {
        let dir = TestDir::new("layer_order");
        let red_path = dir.path().join("red.png");
        let blue_path = dir.path().join("blue.png");

        RgbaImage::from_pixel(20, 20, Rgba([255, 0, 0, 255]))
            .save(&red_path)
            .unwrap();
        RgbaImage::from_pixel(20, 20, Rgba([0, 0, 255, 255]))
            .save(&blue_path)
            .unwrap();

        let info = test_info(40, 40);
        let params = CanvasParams::new(
            Rgb::BLACK,
            vec![
                CanvasLayer {
                    id: "1".into(),
                    kind: CanvasLayerKind::Image {
                        path: red_path.to_string_lossy().into_owned(),
                        fit: FitMode::Stretch,
                    },
                    x: 5.0,
                    y: 5.0,
                    w: 20.0,
                    h: 20.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "2".into(),
                    kind: CanvasLayerKind::Image {
                        path: blue_path.to_string_lossy().into_owned(),
                        fit: FitMode::Stretch,
                    },
                    x: 10.0,
                    y: 10.0,
                    w: 20.0,
                    h: 20.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
            ],
        )
        .unwrap();

        let img = render_canvas(&info, &params, 0, &[]).unwrap();
        assert_eq!(pixel_at(&img, 0, 0), [0, 0, 0]);
        assert_eq!(pixel_at(&img, 7, 7), [255, 0, 0]);
        assert_eq!(pixel_at(&img, 15, 15), [0, 0, 255]);
    }

    #[test]
    fn out_of_bounds_layers_clip_cleanly() {
        let dir = TestDir::new("oob");
        let green_path = dir.path().join("green.png");
        RgbaImage::from_pixel(20, 20, Rgba([0, 255, 0, 255]))
            .save(&green_path)
            .unwrap();

        let info = test_info(30, 30);
        let params = CanvasParams::new(
            Rgb::BLACK,
            vec![
                CanvasLayer {
                    id: "neg".into(),
                    kind: CanvasLayerKind::Image {
                        path: green_path.to_string_lossy().into_owned(),
                        fit: FitMode::Stretch,
                    },
                    x: -10.0,
                    y: -10.0,
                    w: 20.0,
                    h: 20.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "txt".into(),
                    kind: CanvasLayerKind::Text {
                        text: "TEST".into(),
                        font_size: 20.0,
                        color: Rgb::WHITE,
                        align: TextAlign::Left,
                    },
                    x: 20.0,
                    y: 20.0,
                    w: 50.0,
                    h: 20.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
            ],
        )
        .unwrap();

        let img = render_canvas(&info, &params, 0, &[]).unwrap();
        assert_eq!((img.width, img.height), (30, 30));
        assert_eq!(pixel_at(&img, 5, 5), [0, 255, 0]);
        assert_eq!(pixel_at(&img, 15, 5), [0, 0, 0]);
    }

    #[test]
    fn animated_gif_layers_share_timeline_and_respect_max_fps() {
        let dir = TestDir::new("gif");
        let gif_path = dir.path().join("anim.gif");
        {
            let file = File::create(&gif_path).unwrap();
            let mut enc = GifEncoder::new(file);
            let f1 = Frame::from_parts(
                RgbaImage::from_pixel(10, 10, Rgba([255, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            let f2 = Frame::from_parts(
                RgbaImage::from_pixel(10, 10, Rgba([0, 255, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            enc.encode_frames([f1, f2]).unwrap();
        }

        let info = test_info(20, 20);
        let params = CanvasParams::new(
            Rgb::BLACK,
            vec![CanvasLayer {
                id: "gif".into(),
                kind: CanvasLayerKind::Image {
                    path: gif_path.to_string_lossy().into_owned(),
                    fit: FitMode::Stretch,
                },
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
                rotation: 0.0,
                opacity: 1.0,
                visible: true,
                locked: false,
            }],
        )
        .unwrap();

        let mut renderer = CanvasRenderer::new(&info, params, 0).unwrap();
        assert_eq!(renderer.frame_count(), 2);
        let key = CanvasKey::new(vec![]);
        let frame0 = renderer.frame_at(&key, 0).unwrap();
        let frame1 = renderer.frame_at(&key, 1).unwrap();
        assert_eq!(pixel_at(&frame0, 5, 5), [255, 0, 0]);
        assert_eq!(pixel_at(&frame1, 5, 5), [0, 255, 0]);
        let _ = renderer.frame_at(&key, 0).unwrap();
        assert_eq!(renderer.renders(), 2);

        let key = GaugeKey::from_reading(Some((67.0, SensorUnit::Celsius)));
        let formatted = format_sensor_text(key, None, None);
        assert_eq!(formatted, "67℃");
        assert!(!formatted.contains("°C"));
    }

    #[test]
    fn widget_layers_render_inside_box_and_preserve_aspect() {
        let info = test_info(400, 300);
        let cases = vec![
            CanvasLayerKind::Ring {
                card: false,
                source: ValueSource {
                    auto_scale: false,
                    sensor: "gpu0:temp".into(),
                    min: 0.0,
                    max: 100.0,
                    decimals: 0,
                },
                style: RingStyle::Arc,
                label: Some("GPU".into()),
                unit: None,
                fill: CanvasPaint::Gradient {
                    from: Rgb::new(0x00, 0xe5, 0xff),
                    to: Rgb::new(0xff, 0x00, 0x80),
                },
                track: Rgb::new(0x20, 0x20, 0x20),
                thickness: 0.14,
                text: TextStyle::default(),
            },
            CanvasLayerKind::Bar {
                card: false,
                source: ValueSource {
                    auto_scale: false,
                    sensor: "system:cpu.load".into(),
                    min: 0.0,
                    max: 100.0,
                    decimals: 1,
                },
                style: BarStyle::Inline,
                label: Some("CPU".into()),
                unit: None,
                fill: CanvasPaint::Solid {
                    color: Rgb::new(0x22, 0xc5, 0x5e),
                },
                track: Rgb::new(0x20, 0x20, 0x20),
                text: TextStyle::default(),
            },
            CanvasLayerKind::Value {
                card: false,
                accent_end: None,
                source: ValueSource {
                    auto_scale: false,
                    sensor: "system:ram.load".into(),
                    min: 0.0,
                    max: 100.0,
                    decimals: 0,
                },
                label: Some("RAM".into()),
                unit: None,
                text: TextStyle::default(),
                accent: Some(Rgb::new(0xf5, 0x9e, 0x0b)),
            },
            CanvasLayerKind::Clock {
                card: false,
                accent: None,
                format: ClockFormat::HhMmSs,
                text: TextStyle::default(),
            },
            CanvasLayerKind::Date {
                format: DateFormat::Iso,
                text: TextStyle::default(),
            },
        ];

        for kind in cases {
            let params = CanvasParams::new(
                Rgb::BLACK,
                vec![CanvasLayer {
                    id: "w".into(),
                    kind,
                    x: 50.0,
                    y: 50.0,
                    w: 300.0,
                    h: 120.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                }],
            )
            .unwrap();
            let mut r = CanvasRenderer::new(&info, params, 0).unwrap();
            let key = CanvasKey::new(vec![GaugeKey::from_reading_decimals(
                Some((65.4, SensorUnit::Celsius)),
                1,
            )])
            .with_clock(Some(870), Some(42), Some(20261218));
            let img = r.frame_at(&key, 0).unwrap();
            let (x0, y0, x1, y1) = non_black_bounds(&img).expect("widget draws ink");
            assert!(x0 >= 50 && y0 >= 50 && x1 <= 350 && y1 <= 170);
        }

        // Aspect ratio check: 200x200 Ring inside a wide 300x100 box stays centered in [150..250].
        let ring_params = CanvasParams::new(
            Rgb::BLACK,
            vec![CanvasLayer {
                id: "ring".into(),
                kind: CanvasLayerKind::Ring {
                    card: false,
                    source: ValueSource {
                        auto_scale: false,
                        sensor: "gpu0:temp".into(),
                        min: 0.0,
                        max: 100.0,
                        decimals: 0,
                    },
                    style: RingStyle::Full,
                    label: Some("GPU".into()),
                    unit: None,
                    fill: CanvasPaint::Solid {
                        color: Rgb::new(0x00, 0xe5, 0xff),
                    },
                    track: Rgb::new(0x20, 0x20, 0x20),
                    thickness: 0.14,
                    text: TextStyle::default(),
                },
                x: 50.0,
                y: 50.0,
                w: 300.0,
                h: 100.0,
                rotation: 0.0,
                opacity: 1.0,
                visible: true,
                locked: false,
            }],
        )
        .unwrap();
        let img =
            render_canvas(&info, &ring_params, 0, &[Some((75.0, SensorUnit::Celsius))]).unwrap();
        let (x0, _, x1, _) = non_black_bounds(&img).unwrap();
        assert!(x0 >= 148 && x1 <= 252, "ring must not stretch: {x0}..{x1}");
    }

    #[test]
    fn gauge_and_panel_render_is_deterministic_after_refactor() {
        use crate::{render_gauge, render_panel, GaugeParams, PanelParams};
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let g_info = test_info(240, 240);
        let gp = GaugeParams::new(
            "ring",
            "gpu0:temp",
            Some("GPU"),
            0.0,
            100.0,
            Rgb::new(0x00, 0xe5, 0xff),
            Rgb::BLACK,
            None,
        )
        .unwrap();
        let g1 = render_gauge(&g_info, &gp, 0, Some((67.0, SensorUnit::Celsius))).unwrap();
        let g2 = render_gauge(&g_info, &gp, 0, Some((67.0, SensorUnit::Celsius))).unwrap();
        let mut h1 = DefaultHasher::new();
        g1.data.hash(&mut h1);
        let mut h2 = DefaultHasher::new();
        g2.data.hash(&mut h2);
        assert_eq!(h1.finish(), h2.finish());

        let p_info = test_info(960, 240);
        let pp = PanelParams::new(
            "dashboard",
            &["gpu0:temp".into(), "system:cpu.load".into()],
            Rgb::new(0x00, 0xe5, 0xff),
            Rgb::BLACK,
            None,
        )
        .unwrap();
        let p1 = render_panel(
            &p_info,
            &pp,
            0,
            870,
            &[
                Some((67.0, SensorUnit::Celsius)),
                Some((42.0, SensorUnit::Percent)),
            ],
        )
        .unwrap();
        let p2 = render_panel(
            &p_info,
            &pp,
            0,
            870,
            &[
                Some((67.0, SensorUnit::Celsius)),
                Some((42.0, SensorUnit::Percent)),
            ],
        )
        .unwrap();
        assert_eq!(p1.data, p2.data);
    }

    #[test]
    #[ignore = "writes sample widget previews; set ZERORGB_CANVAS_DUMP"]
    fn dump_widget_previews() {
        let dir = std::env::var("ZERORGB_CANVAS_DUMP").unwrap_or_else(|_| ".".into());
        let out_dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(out_dir).unwrap();

        let wide = DisplayInfo {
            width: 1920,
            height: 480,
            shape: DisplayShape::Rect,
            ..test_info(1920, 480)
        };
        let wide_params = CanvasParams::new(
            Rgb::new(0x0b, 0x0d, 0x12),
            vec![
                CanvasLayer {
                    id: "r_full".into(),
                    kind: CanvasLayerKind::Ring {
                        card: false,
                        source: ValueSource {
                            auto_scale: false,
                            sensor: "gpu0:temp".into(),
                            min: 0.0,
                            max: 100.0,
                            decimals: 0,
                        },
                        style: RingStyle::Full,
                        label: Some("GPU".into()),
                        unit: None,
                        fill: CanvasPaint::Gradient {
                            from: Rgb::new(0x00, 0xe5, 0xff),
                            to: Rgb::new(0x7c, 0x3a, 0xed),
                        },
                        track: Rgb::new(0x1e, 0x29, 0x3b),
                        thickness: 0.18,
                        text: TextStyle::default(),
                    },
                    x: 40.0,
                    y: 40.0,
                    w: 360.0,
                    h: 400.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "r_arc".into(),
                    kind: CanvasLayerKind::Ring {
                        card: false,
                        source: ValueSource {
                            auto_scale: false,
                            sensor: "system:cpu.load".into(),
                            min: 0.0,
                            max: 100.0,
                            decimals: 1,
                        },
                        style: RingStyle::Arc,
                        label: Some("CPU".into()),
                        unit: None,
                        fill: CanvasPaint::Solid {
                            color: Rgb::new(0x22, 0xc5, 0x5e),
                        },
                        track: Rgb::new(0x1e, 0x29, 0x3b),
                        thickness: 0.16,
                        text: TextStyle {
                            font: zerorgb_core::display::FontFamily::Condensed,
                            bold: true,
                            color: Rgb::WHITE,
                        },
                    },
                    x: 420.0,
                    y: 40.0,
                    w: 360.0,
                    h: 400.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "clock".into(),
                    kind: CanvasLayerKind::Clock {
                        card: false,
                        accent: None,
                        format: ClockFormat::HhMmSs,
                        text: TextStyle {
                            font: zerorgb_core::display::FontFamily::Mono,
                            bold: true,
                            color: Rgb::WHITE,
                        },
                    },
                    x: 800.0,
                    y: 40.0,
                    w: 440.0,
                    h: 140.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "date".into(),
                    kind: CanvasLayerKind::Date {
                        format: DateFormat::Long,
                        text: TextStyle {
                            font: zerorgb_core::display::FontFamily::Serif,
                            bold: false,
                            color: Rgb::new(0x94, 0xa3, 0xb8),
                        },
                    },
                    x: 800.0,
                    y: 190.0,
                    w: 440.0,
                    h: 70.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "val".into(),
                    kind: CanvasLayerKind::Value {
                        card: false,
                        accent_end: None,
                        source: ValueSource {
                            auto_scale: false,
                            sensor: "gpu0:power".into(),
                            min: 0.0,
                            max: 400.0,
                            decimals: 0,
                        },
                        label: Some("PWR".into()),
                        unit: None,
                        text: TextStyle::default(),
                        accent: Some(Rgb::new(0xf5, 0x9e, 0x0b)),
                    },
                    x: 860.0,
                    y: 280.0,
                    w: 320.0,
                    h: 160.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "bar_s".into(),
                    kind: CanvasLayerKind::Bar {
                        card: false,
                        source: ValueSource {
                            auto_scale: false,
                            sensor: "system:ram.load".into(),
                            min: 0.0,
                            max: 100.0,
                            decimals: 0,
                        },
                        style: BarStyle::Stacked,
                        label: Some("RAM".into()),
                        unit: None,
                        fill: CanvasPaint::Gradient {
                            from: Rgb::new(0x38, 0xbd, 0xf8),
                            to: Rgb::new(0x63, 0x66, 0xf1),
                        },
                        track: Rgb::new(0x1e, 0x29, 0x3b),
                        text: TextStyle::default(),
                    },
                    x: 1280.0,
                    y: 60.0,
                    w: 580.0,
                    h: 110.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "bar_i".into(),
                    kind: CanvasLayerKind::Bar {
                        card: false,
                        source: ValueSource {
                            auto_scale: false,
                            sensor: "gpu0:load".into(),
                            min: 0.0,
                            max: 100.0,
                            decimals: 0,
                        },
                        style: BarStyle::Inline,
                        label: Some("GPU 溫度".into()),
                        unit: None,
                        fill: CanvasPaint::Solid {
                            color: Rgb::new(0xec, 0x48, 0x99),
                        },
                        track: Rgb::new(0x1e, 0x29, 0x3b),
                        text: TextStyle::default(),
                    },
                    x: 1280.0,
                    y: 220.0,
                    w: 580.0,
                    h: 80.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
            ],
        )
        .unwrap();
        let wide_key = CanvasKey::new(vec![
            GaugeKey::from_reading(Some((67.0, SensorUnit::Celsius))),
            GaugeKey::from_reading_decimals(Some((42.5, SensorUnit::Percent)), 1),
            GaugeKey::from_reading(Some((185.0, SensorUnit::Watts))),
            GaugeKey::from_reading(Some((58.0, SensorUnit::Percent))),
            GaugeKey::from_reading(Some((76.0, SensorUnit::Percent))),
        ])
        .with_clock(Some(14 * 60 + 35), Some(42), Some(20261218));
        let wide_jpg = preview_canvas_jpeg(&wide, &wide_params, 0, &wide_key, 1920, &[]).unwrap();
        image::load_from_memory(&wide_jpg)
            .unwrap()
            .save(out_dir.join("wide_widgets_1920x480.png"))
            .unwrap();

        let round = DisplayInfo {
            width: 400,
            height: 400,
            shape: DisplayShape::Circle,
            ..test_info(400, 400)
        };
        let round_params = CanvasParams::new(
            Rgb::new(0x0b, 0x0d, 0x12),
            vec![
                CanvasLayer {
                    id: "r".into(),
                    kind: CanvasLayerKind::Ring {
                        card: false,
                        source: ValueSource {
                            auto_scale: false,
                            sensor: "system:cpu.load".into(),
                            min: 0.0,
                            max: 100.0,
                            decimals: 0,
                        },
                        style: RingStyle::Arc,
                        label: Some("CPU".into()),
                        unit: None,
                        fill: CanvasPaint::Gradient {
                            from: Rgb::new(0x00, 0xe5, 0xff),
                            to: Rgb::new(0x22, 0xc5, 0x5e),
                        },
                        track: Rgb::new(0x1e, 0x29, 0x3b),
                        thickness: 0.16,
                        text: TextStyle::default(),
                    },
                    x: 40.0,
                    y: 25.0,
                    w: 320.0,
                    h: 260.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
                CanvasLayer {
                    id: "c".into(),
                    kind: CanvasLayerKind::Clock {
                        card: false,
                        accent: None,
                        format: ClockFormat::H12Mm,
                        text: TextStyle::default(),
                    },
                    x: 80.0,
                    y: 285.0,
                    w: 240.0,
                    h: 70.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                },
            ],
        )
        .unwrap();
        let round_key = CanvasKey::new(vec![GaugeKey::from_reading(Some((
            54.0,
            SensorUnit::Percent,
        )))])
        .with_clock(Some(14 * 60 + 35), None, None);
        let round_jpg =
            preview_canvas_jpeg(&round, &round_params, 0, &round_key, 400, &[]).unwrap();
        let mut rgba = image::load_from_memory(&round_jpg).unwrap().to_rgba8();
        for (x, y, px) in rgba.enumerate_pixels_mut() {
            let dx = x as f32 - 200.0;
            let dy = y as f32 - 200.0;
            if dx * dx + dy * dy > 200.0 * 200.0 {
                *px = Rgba([0, 0, 0, 0]);
            }
        }
        rgba.save(out_dir.join("round_widgets_400x400.png"))
            .unwrap();
    }

    /// Canvas layers of an example design file, scaled to a `w` x `h` screen.
    fn design_layers(json: &str, w: u32, h: u32) -> Vec<CanvasLayer> {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, wd)| {
                let g = |k: &str| wd[k].as_f64().unwrap() as f32;
                serde_json::from_value(serde_json::json!({
                    "id": format!("w{i}"), "kind": wd["kind"],
                    "x": g("x") * w as f32, "y": g("y") * h as f32,
                    "w": g("w") * w as f32, "h": g("h") * h as f32,
                }))
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn incremental_frames_match_full_redraws() {
        let designs = [
            (
                include_str!("../../../designs/wide-dashboard/design.json"),
                1920,
                480,
            ),
            (
                include_str!("../../../designs/square-stats/design.json"),
                320,
                320,
            ),
            (
                include_str!("../../../designs/round-ring/design.json"),
                400,
                400,
            ),
            (
                include_str!("../../../designs/panel-dashboard/design.json"),
                1920,
                480,
            ),
            (
                include_str!("../../../designs/gauge-ring/design.json"),
                400,
                400,
            ),
        ];
        for (json, w, h) in designs {
            let layers = design_layers(json, w, h);
            let params = CanvasParams::new(Rgb::new(5, 10, 24), layers.clone()).unwrap();
            let mut r = CanvasRenderer::new(&test_info(w, h), params.clone(), 0).unwrap();
            let slots = params.sensors().len();
            let overlay = |shade: u8, l: &CanvasLayer| {
                RgbaImage::from_pixel(l.w as u32, l.h as u32, Rgba([shade, 120, 200, 200]))
            };
            for (idx, l) in layers.iter().enumerate() {
                if matches!(l.kind, CanvasLayerKind::Html { .. }) {
                    r.set_html_overlay(idx, &overlay(10, l));
                }
            }
            for step in 0..14usize {
                // Move one or two sensors per step, and the clock every fifth.
                let key = CanvasKey::new(
                    (0..slots)
                        .map(|s| {
                            let moved = step * 3 + s * 7;
                            let v =
                                if s == step % slots.max(1) || s == (step * 2 + 1) % slots.max(1) {
                                    (moved % 97) as f32
                                } else {
                                    (s * 11 % 90) as f32
                                };
                            GaugeKey::from_reading_decimals(Some((v, SensorUnit::Percent)), 0)
                        })
                        .collect(),
                )
                .with_clock(Some((step / 5) as u16 + 600), None, Some(20261218));
                if step == 8 {
                    for (idx, l) in layers.iter().enumerate() {
                        if matches!(l.kind, CanvasLayerKind::Html { .. }) {
                            r.set_html_overlay(idx, &overlay(200, l));
                            break;
                        }
                    }
                }
                r.frame_at(&key, 0).unwrap();
                let want = r.render_pixmap(&key, 0);
                let got = &r.last.as_ref().unwrap().pm;
                let worst = want
                    .data()
                    .iter()
                    .zip(got.data())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert_eq!(
                    worst, 0,
                    "{w}x{h} step {step}: repainted canvas differs from a full draw"
                );
            }
        }
    }

    #[test]
    fn a_named_html_bitmap_is_only_uploaded_once() {
        let layer: CanvasLayer = serde_json::from_value(serde_json::json!({
            "id": "h", "kind": {"type": "html", "widget": "ring", "params": {}},
            "x": 0, "y": 0, "w": 40, "h": 40,
        }))
        .unwrap();
        let params = CanvasParams::new(Rgb::new(0, 0, 0), vec![layer]).unwrap();
        let mut r = CanvasRenderer::new(&test_info(64, 64), params, 0).unwrap();
        let red = RgbaImage::from_pixel(40, 40, Rgba([255, 0, 0, 255]));
        let green = RgbaImage::from_pixel(40, 40, Rgba([0, 255, 0, 255]));
        let key = CanvasKey::new(vec![]);
        assert!(r.set_html_overlay_keyed(0, 1, &red));
        let first = r.frame_at(&key, 0).unwrap();
        assert!(
            !r.set_html_overlay_keyed(0, 1, &green),
            "same id keeps the bitmap"
        );
        assert_eq!(first.data, r.frame_at(&key, 0).unwrap().data);
        assert!(r.set_html_overlay_keyed(0, 2, &green));
        assert_ne!(first.data, r.frame_at(&key, 0).unwrap().data);
    }

    #[test]
    fn layer_split_puts_widgets_only_in_overlay_and_background_only_in_background() {
        let mut info = test_info(48, 96); // native portrait 48x96, mounted sideways -> 96x48 upright
        info.rotation_offset = 90;
        info.format = ImageFormat::Rgb888;
        let bg_color = Rgb::new(10, 40, 120);
        // One bright green widget only in the top-left upright corner (0..20, 0..20).
        let layer = CanvasLayer {
            id: "bar".into(),
            kind: CanvasLayerKind::Text {
                text: "42".into(),
                font_size: 16.0,
                color: Rgb::new(0, 255, 0),
                align: TextAlign::Center,
            },
            x: 0.0,
            y: 0.0,
            w: 32.0,
            h: 24.0,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
        };
        let html_layer = CanvasLayer {
            id: "card".into(),
            kind: CanvasLayerKind::Html {
                widget: "stat-card".into(),
                version: None,
                params: serde_json::Map::new(),
            },
            x: 40.0,
            y: 4.0,
            w: 24.0,
            h: 20.0,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
        };
        let params = CanvasParams::new(bg_color, vec![layer, html_layer]).unwrap();

        // Background layer: solid bg_color everywhere, zero widgets.
        let bg = render_canvas_background_still(&info, params.background_color, None, 0).unwrap();
        assert_eq!((bg.width, bg.height), (48, 96));
        for px in bg.data.as_chunks::<3>().0 {
            assert_eq!(*px, [10, 40, 120], "background must contain only bg_color");
        }

        // Overlay layer: transparent outside widgets, widget pixels inside widget box.
        let mut r = CanvasRenderer::new_overlay(&info, params, 0, None).unwrap();
        r.set_html_overlay(1, &RgbaImage::from_pixel(24, 20, Rgba([255, 60, 0, 255])));
        let png_bytes = r.overlay_png_at(&CanvasKey::new(vec![]), 0).unwrap();
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = image::load_from_memory(&png_bytes).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (48, 96));

        // Upright (40..64, 4..24) rotated 90 deg CW into 48x96 -> x in [24..44), y in [40..64).
        let inside = decoded.get_pixel(32, 50);
        assert_eq!(inside.0[3], 255, "widget area must be opaque");
        assert!(
            inside.0[0] > 200,
            "widget pixel must be widget color, not bg"
        );

        // Upright bottom-right (x=80, y=40) rotated 90 deg CW -> native (48-1-40=7, 80) is outside all widgets.
        let outside = decoded.get_pixel(7, 80);
        assert_eq!(
            outside.0,
            [0, 0, 0, 0],
            "outside widgets must be fully transparent"
        );

        // Incremental partial repaint in overlay mode also matches full draw exactly.
        let key2 = CanvasKey::new(vec![]).with_clock(Some(10), None, None);
        r.set_html_overlay(1, &RgbaImage::from_pixel(24, 20, Rgba([0, 200, 255, 180])));
        let png2 = r.overlay_png_at(&key2, 0).unwrap();
        let want_pm = r.render_pixmap(&key2, 0);
        let got_pm = &r.last.as_ref().unwrap().pm;
        assert_eq!(want_pm.data(), got_pm.data());
        let decoded2 = image::load_from_memory(&png2).unwrap().into_rgba8();
        assert_eq!(decoded2.get_pixel(7, 80).0, [0, 0, 0, 0]);
        let semi = decoded2.get_pixel(32, 50);
        assert_eq!(semi.0[3], 180, "semi-transparent alpha preserved");
        assert!(semi.0[2] > 230, "unpremultiplied blue channel preserved");
    }

    #[test]
    fn html_layer_without_overlay_draws_placeholder() {
        let layer: CanvasLayer = serde_json::from_value(serde_json::json!({
            "id": "h", "kind": {"type": "html", "widget": "ring", "params": {}},
            "x": 10, "y": 10, "w": 160, "h": 100,
        }))
        .unwrap();
        let params = CanvasParams::new(Rgb::new(0, 0, 0), vec![layer]).unwrap();
        let r = CanvasRenderer::new(&test_info(200, 140), params, 0).unwrap();
        let pm = r.render_pixmap(&CanvasKey::new(vec![]), 0);
        // Placeholder card + text should produce non-black pixels inside the layer bounds.
        let lit = pm
            .pixels()
            .iter()
            .filter(|p| p.red() > 20 || p.green() > 20 || p.blue() > 20)
            .count();
        assert!(lit > 100, "expected visible placeholder, got {lit} lit px");
    }

    #[test]
    fn image_layer_empty_and_missing_draw_placeholders_in_preview_and_valid_renders_pixels() {
        let dir = TestDir::new("image_widget");
        let img_path = dir.path().join("photo.png");
        RgbaImage::from_pixel(32, 16, Rgba([20, 180, 240, 255]))
            .save(&img_path)
            .unwrap();

        // Empty path draws placeholder in preview (`preview_canvas_jpeg`) without failing.
        let empty_layer = CanvasLayer {
            id: "empty".into(),
            kind: CanvasLayerKind::Image {
                path: String::new(),
                fit: FitMode::Cover,
            },
            x: 10.0,
            y: 10.0,
            w: 100.0,
            h: 80.0,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
        };
        let params_empty = CanvasParams::new(Rgb::BLACK, vec![empty_layer]).unwrap();
        let r_empty = CanvasRenderer::build(
            &test_info(140, 120),
            params_empty,
            0,
            (140, 120),
            BackdropMode::Still,
            None,
        )
        .unwrap();
        let pm_empty = r_empty.render_pixmap(&CanvasKey::new(vec![]), 0);
        let lit_empty = pm_empty
            .pixels()
            .iter()
            .filter(|p| p.red() > 15 || p.green() > 15 || p.blue() > 15)
            .count();
        assert!(
            lit_empty > 50,
            "empty image preview should draw placeholder"
        );

        // Missing file draws placeholder in preview (`still_only = true`) instead of failing.
        let missing_layer = CanvasLayer {
            id: "missing".into(),
            kind: CanvasLayerKind::Image {
                path: dir.path().join("nope.png").to_string_lossy().into_owned(),
                fit: FitMode::Contain,
            },
            x: 10.0,
            y: 10.0,
            w: 100.0,
            h: 80.0,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
        };
        let params_missing = CanvasParams::new(Rgb::BLACK, vec![missing_layer]).unwrap();
        let r_missing = CanvasRenderer::build(
            &test_info(140, 120),
            params_missing,
            0,
            (140, 120),
            BackdropMode::Still,
            None,
        )
        .unwrap();
        let pm_missing = r_missing.render_pixmap(&CanvasKey::new(vec![]), 0);
        let lit_missing = pm_missing
            .pixels()
            .iter()
            .filter(|p| p.red() > 15 || p.green() > 15 || p.blue() > 15)
            .count();
        assert!(
            lit_missing > 50,
            "missing image preview should draw placeholder"
        );

        // Valid image renders exact color pixels onto device frame and Contain preserves letterbox.
        let valid_layer = CanvasLayer {
            id: "valid".into(),
            kind: CanvasLayerKind::Image {
                path: img_path.to_string_lossy().into_owned(),
                fit: FitMode::Contain,
            },
            x: 20.0,
            y: 20.0,
            w: 80.0,
            h: 80.0,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
        };
        let params_valid = CanvasParams::new(Rgb::BLACK, vec![valid_layer]).unwrap();
        let img = render_canvas(&test_info(120, 120), &params_valid, 0, &[]).unwrap();
        // Top strip of 80x80 Contain box for 2:1 image is letterboxed black; center (60, 60) is cyan.
        assert_eq!(pixel_at(&img, 60, 22), [0, 0, 0]);
        assert_eq!(pixel_at(&img, 60, 60), [20, 180, 240]);
    }
}
