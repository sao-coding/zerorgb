//! Live sensor gauges: vector-drawn (`tiny-skia`) round dials and a minimal big-number style.
//!
//! A [`GaugeRenderer`] is bound to one display, one gauge configuration and one user rotation.
//! The sensor value is quantized to an integer bucket ([`GaugeKey`]); encoded frames are kept in
//! a small LRU ([`GaugeCache`]) so a value that was shown before costs neither drawing nor JPEG
//! encoding. The runtime shares one renderer between all screens with identical configuration.

use crate::font;
use crate::{check_args, encode, fit_image, open_source, rotate, RenderError, Result};
use image::imageops::FilterType;
use image::RgbImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tiny_skia::{Color, LineCap, LineJoin, Paint, Pixmap, Stroke};
use zerorgb_core::display::{DisplayInfo, EncodedImage, ImageFormat, GAUGE_STYLES};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;

/// Frames kept per renderer.
pub const GAUGE_CACHE_CAP: usize = 128;
/// Background images are darkened to this brightness for legibility.
pub const BACKGROUND_DIM: f32 = 0.55;

/// Everything that decides how a gauge looks except the value.
#[derive(Debug, Clone, PartialEq)]
pub struct GaugeParams {
    pub style: String,
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub accent: Rgb,
    pub background_color: Rgb,
    pub background: Option<PathBuf>,
    /// End color of the gradient (derived from `accent` unless set).
    pub accent_end: Rgb,
    pub text_color: Rgb,
    /// `None` = derived from the unit (TEMP, LOAD, RPM, ...).
    pub sublabel: Option<String>,
}

impl GaugeParams {
    /// `label: None` derives a short name from the sensor key (see [`default_gauge_label`]).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        style: &str,
        sensor: &str,
        label: Option<&str>,
        min: f32,
        max: f32,
        accent: Rgb,
        background_color: Rgb,
        background: Option<&str>,
    ) -> Result<Self> {
        if !GAUGE_STYLES.contains(&style) {
            return Err(RenderError::Invalid(format!(
                "unknown gauge style {style:?}"
            )));
        }
        if !(min.is_finite() && max.is_finite() && max > min) {
            return Err(RenderError::Invalid("gauge needs finite min < max".into()));
        }
        let label = match label.map(str::trim) {
            Some(l) if !l.is_empty() => l.to_owned(),
            _ => default_gauge_label(sensor),
        };
        Ok(Self {
            style: style.to_owned(),
            label,
            min,
            max,
            accent,
            background_color,
            background: background
                .filter(|b| !b.trim().is_empty())
                .map(PathBuf::from),
            accent_end: derive_end(accent),
            text_color: Rgb::WHITE,
            sublabel: None,
        })
    }

    /// Gradient end color, text color and sub label (`None` / blank keep the derived defaults).
    #[must_use]
    pub fn with_look(
        mut self,
        accent_end: Option<Rgb>,
        text_color: Rgb,
        sublabel: Option<&str>,
    ) -> Self {
        if let Some(e) = accent_end {
            self.accent_end = e;
        }
        self.text_color = text_color;
        self.sublabel = sublabel
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self
    }
}

/// Short uppercase label for a sensor key such as `gpu0:temp` -> `GPU`, `system:cpu.load` -> `CPU`.
pub fn default_gauge_label(sensor: &str) -> String {
    let lower = sensor.to_ascii_lowercase();
    for (needle, label) in [
        ("gpu", "GPU"),
        ("cpu", "CPU"),
        ("ram", "RAM"),
        ("mem", "RAM"),
        ("pump", "PUMP"),
        ("fan", "FAN"),
        ("coolant", "COOLANT"),
        ("liquid", "LIQUID"),
    ] {
        if lower.contains(needle) {
            return label.to_owned();
        }
    }
    let tail = lower.rsplit([':', '/', '.']).next().unwrap_or("");
    tail.chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase()
}

/// What a gauge frame depends on: the rounded value, decimal precision, and the unit (`None` = no reading).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GaugeKey {
    pub bucket: Option<i32>,
    unit: u8,
    decimals: u8,
}

impl GaugeKey {
    pub const NONE: GaugeKey = GaugeKey {
        bucket: None,
        unit: 0,
        decimals: 0,
    };

    /// Quantize a sensor reading to integer precision; non-finite values count as "no reading".
    pub fn from_reading(reading: Option<(f32, SensorUnit)>) -> Self {
        Self::from_reading_decimals(reading, 0)
    }

    /// Quantize a sensor reading with `decimals` (clamped to `0..=2`).
    pub fn from_reading_decimals(reading: Option<(f32, SensorUnit)>, decimals: u8) -> Self {
        let d = decimals.min(2);
        let scale = 10f32.powi(i32::from(d));
        match reading {
            Some((v, unit)) if v.is_finite() => GaugeKey {
                bucket: Some((v * scale).round().clamp(-9_999_900.0, 9_999_900.0) as i32),
                unit: match unit {
                    SensorUnit::Celsius => 1,
                    SensorUnit::Rpm => 2,
                    SensorUnit::Percent => 3,
                    SensorUnit::Watts => 4,
                    SensorUnit::Mhz => 5,
                    SensorUnit::Megabytes => 6,
                    SensorUnit::Other => 0,
                },
                decimals: d,
            },
            _ => Self::NONE,
        }
    }

    /// Numeric value as a formatted string (`"--"` when missing).
    pub fn formatted_number(self) -> String {
        let Some(b) = self.bucket else {
            return "--".to_owned();
        };
        match self.decimals {
            0 => b.to_string(),
            1 => {
                let sign = if b < 0 { "-" } else { "" };
                let abs = b.abs();
                format!("{sign}{}.{}", abs / 10, abs % 10)
            }
            _ => {
                let sign = if b < 0 { "-" } else { "" };
                let abs = b.abs();
                format!("{sign}{}.{:02}", abs / 100, abs % 100)
            }
        }
    }

    /// Numeric value as `f32` (for range fraction calculations).
    pub fn numeric_value(self) -> Option<f32> {
        let b = self.bucket?;
        let scale = 10f32.powi(i32::from(self.decimals));
        Some(b as f32 / scale)
    }

    /// Natural full scale of the unit, for panels that have no per-sensor scale setting.
    pub(crate) fn default_max(self) -> f32 {
        match self.unit {
            2 => 3000.0,
            4 => 400.0,
            5 => 6000.0,
            6 => 16384.0,
            _ => 100.0,
        }
    }

    pub(crate) fn unit_text(self) -> &'static str {
        match self.unit {
            1 => "℃",
            2 => "RPM",
            3 => "%",
            4 => "W",
            5 => "MHZ",
            6 => "MB",
            _ => "",
        }
    }
}

/// Small LRU of encoded frames.
pub struct FrameCache<K, V = EncodedImage> {
    cap: usize,
    tick: u64,
    map: HashMap<K, (Arc<V>, u64)>,
}

/// Gauge frames by value and background frame index.
pub type GaugeCache = FrameCache<(GaugeKey, usize)>;

impl<K: std::hash::Hash + Eq + Clone, V> FrameCache<K, V> {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            tick: 0,
            map: HashMap::new(),
        }
    }

    pub fn get(&mut self, key: &K) -> Option<Arc<V>> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(key).map(|e| {
            e.1 = tick;
            Arc::clone(&e.0)
        })
    }

    pub fn put(&mut self, key: K, frame: Arc<V>) {
        self.tick += 1;
        if !self.map.contains_key(&key) && self.map.len() >= self.cap {
            if let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, e)| e.1)
                .map(|(k, _)| k.clone())
            {
                self.map.remove(&oldest);
            }
        }
        self.map.insert(key, (frame, self.tick));
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Animated backgrounds keep at most this many frames.
pub const MAX_BACKGROUND_FRAMES: usize = 60;
/// Animated backgrounds are played at this frame rate at most.
const BACKGROUND_FPS: u32 = 12;
/// Memory budget for the decoded frames of an animated background.
const BACKGROUND_BUDGET: usize = 96 * 1024 * 1024;

/// Prepared background of a gauge or panel: a flat color, one dimmed image, or the pre-scaled
/// and pre-dimmed frames of an animated GIF (frame count and rate limited, see
/// [`MAX_BACKGROUND_FRAMES`]).
pub(crate) struct Backdrop {
    /// Never empty; the delay is meaningful for animations only.
    frames: Vec<(Pixmap, Duration)>,
}

impl Backdrop {
    /// `size` is the upright size the overlay is drawn at.
    pub(crate) fn new(
        info: &DisplayInfo,
        size: (u32, u32),
        path: Option<&Path>,
        flat: Rgb,
    ) -> Result<Self> {
        let blank = || {
            Pixmap::new(size.0, size.1)
                .ok_or_else(|| RenderError::Invalid("display has no size".into()))
        };
        let Some(path) = path else {
            let mut pm = blank()?;
            pm.fill(color(flat, 255));
            return Ok(Self {
                frames: vec![(pm, Duration::ZERO)],
            });
        };
        let dimmed = |src: RgbImage, filter: FilterType| -> Result<Pixmap> {
            let fitted = fit_image(
                src,
                size.0,
                size.1,
                zerorgb_core::display::FitMode::Cover,
                0,
                filter,
            );
            let mut pm = blank()?;
            let data = pm.data_mut();
            for (i, rgb) in fitted.pixels().enumerate() {
                for (c, v) in rgb.0.iter().enumerate() {
                    data[i * 4 + c] = (f32::from(*v) * BACKGROUND_DIM).round() as u8;
                }
                data[i * 4 + 3] = 255;
            }
            Ok(pm)
        };
        // Pass 1: frame timing only (frames are dropped right away), so memory stays flat.
        let mut source = open_source(path)?;
        let (first, d0) = source
            .next()
            .ok_or_else(|| RenderError::Decode("image has no frames".into()))??;
        let norm = |d: Duration| {
            if d < crate::MIN_GIF_DELAY {
                crate::DEFAULT_GIF_DELAY
            } else {
                d
            }
        };
        let mut delays = vec![norm(d0)];
        for item in source {
            delays.push(norm(item?.1));
        }
        if delays.len() == 1 {
            return Ok(Self {
                frames: vec![(dimmed(first, FilterType::Lanczos3)?, Duration::ZERO)],
            });
        }
        let interval =
            Duration::from_secs_f64(1.0 / f64::from(info.max_fps.clamp(1, BACKGROUND_FPS)));
        let mut starts = Vec::with_capacity(delays.len());
        let mut t = Duration::ZERO;
        for d in &delays {
            starts.push(t);
            t += *d;
        }
        let total = t;
        // Keep a frame once `interval` has passed since the last kept one, then thin evenly.
        let mut keep = vec![0usize];
        for (i, s) in starts.iter().enumerate().skip(1) {
            if *s + Duration::from_millis(1) >= starts[*keep.last().unwrap_or(&0)] + interval {
                keep.push(i);
            }
        }
        let cap = MAX_BACKGROUND_FRAMES
            .min(BACKGROUND_BUDGET / (size.0 as usize * size.1 as usize * 4).max(1))
            .max(1);
        if keep.len() > cap {
            keep = (0..cap).map(|k| keep[k * keep.len() / cap]).collect();
        }
        if keep.len() == 1 {
            return Ok(Self {
                frames: vec![(dimmed(first, FilterType::Lanczos3)?, Duration::ZERO)],
            });
        }
        // Pass 2: decode again and keep only the selected frames, scaled and dimmed.
        let mut frames = Vec::with_capacity(keep.len());
        let mut next = 0usize;
        for (i, item) in open_source(path)?.enumerate() {
            if next >= keep.len() {
                break;
            }
            let (img, _) = item?;
            if i == keep[next] {
                let end = keep.get(next + 1).map_or(total, |&n| starts[n]);
                frames.push((
                    dimmed(img, FilterType::Triangle)?,
                    end.checked_sub(starts[i]).unwrap().max(interval),
                ));
                next += 1;
            }
        }
        if frames.is_empty() {
            return Err(RenderError::Decode("image has no frames".into()));
        }
        Ok(Self { frames })
    }

    /// Single-frame backdrop for previews: the first frame of `path` (dimmed) or the flat color.
    pub(crate) fn still(size: (u32, u32), path: Option<&Path>, flat: Rgb) -> Result<Self> {
        match path {
            None => {
                let mut pm = Pixmap::new(size.0, size.1)
                    .ok_or_else(|| RenderError::Invalid("display has no size".into()))?;
                pm.fill(color(flat, 255));
                Ok(Self {
                    frames: vec![(pm, Duration::ZERO)],
                })
            }
            Some(p) => {
                let (src, _) = open_source(p)?
                    .next()
                    .ok_or_else(|| RenderError::Decode("image has no frames".into()))??;
                Self::still_rgb(size, src)
            }
        }
    }

    /// Single-frame dimmed backdrop from a pre-decoded RGB image.
    pub(crate) fn still_rgb(size: (u32, u32), src: RgbImage) -> Result<Self> {
        let mut pm = Pixmap::new(size.0, size.1)
            .ok_or_else(|| RenderError::Invalid("display has no size".into()))?;
        let fitted = fit_image(
            src,
            size.0,
            size.1,
            zerorgb_core::display::FitMode::Cover,
            0,
            FilterType::Triangle,
        );
        let data = pm.data_mut();
        for (i, rgb) in fitted.pixels().enumerate() {
            for (c, v) in rgb.0.iter().enumerate() {
                data[i * 4 + c] = (f32::from(*v) * BACKGROUND_DIM).round() as u8;
            }
            data[i * 4 + 3] = 255;
        }
        Ok(Self {
            frames: vec![(pm, Duration::ZERO)],
        })
    }

    /// Transparent single-frame backdrop for hardware overlay rendering.
    pub(crate) fn empty(size: (u32, u32)) -> Result<Self> {
        let pm = Pixmap::new(size.0, size.1)
            .ok_or_else(|| RenderError::Invalid("display has no size".into()))?;
        Ok(Self {
            frames: vec![(pm, Duration::ZERO)],
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.frames.len()
    }

    pub(crate) fn frame(&self, idx: usize) -> &Pixmap {
        &self.frames[idx % self.frames.len()].0
    }

    pub(crate) fn delay(&self, idx: usize) -> Duration {
        self.frames[idx % self.frames.len()].1
    }
}

/// Size of the upright picture for a panel, the user's rotation and the mounting offset.
pub fn upright_size(info: &DisplayInfo, rotation: u16) -> (u32, u32) {
    let offset = info.rotation_offset % 360;
    let (vw, vh) = if offset % 180 == 90 {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    if rotation % 180 == 90 {
        (vh, vw)
    } else {
        (vw, vh)
    }
}

/// `rgba` (`w` x `h`, 4 bytes a pixel) turned clockwise by `deg` (0, 90, 180 or 270); the
/// result is `(pixels, width, height)`. Works in tiles so the transposes stay in cache.
pub(crate) fn rotate_rgba(
    rgba: &[u8],
    w: usize,
    h: usize,
    deg: u16,
) -> (std::borrow::Cow<'_, [u8]>, usize, usize) {
    use std::borrow::Cow;
    const TILE: usize = 32;
    let px = |buf: &mut [u8], di: usize, si: usize| {
        buf[di * 4..di * 4 + 4].copy_from_slice(&rgba[si * 4..si * 4 + 4]);
    };
    match deg {
        90 | 270 => {
            let mut out = vec![0u8; rgba.len()];
            for ty in (0..h).step_by(TILE) {
                for tx in (0..w).step_by(TILE) {
                    for y in ty..(ty + TILE).min(h) {
                        for x in tx..(tx + TILE).min(w) {
                            // The destination is `h` wide and `w` tall.
                            let (dx, dy) = if deg == 90 {
                                (h - 1 - y, x)
                            } else {
                                (y, w - 1 - x)
                            };
                            px(&mut out, dy * h + dx, y * w + x);
                        }
                    }
                }
            }
            (Cow::Owned(out), h, w)
        }
        180 => {
            let mut out = vec![0u8; rgba.len()];
            for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
                let d = (w * h - 1 - i) * 4;
                out[d..d + 4].copy_from_slice(p);
            }
            (Cow::Owned(out), w, h)
        }
        _ => (Cow::Borrowed(rgba), w, h),
    }
}

/// Pixmap -> upright RGB image -> rotated into the panel's native orientation -> encoded.
pub(crate) fn finish_frame(
    info: &DisplayInfo,
    rotation: u16,
    pm: &Pixmap,
    memo: &crate::QualityMemo,
) -> Result<EncodedImage> {
    // An opaque pixmap goes to the JPEG encoder as it is (alpha is ignored), turned into the
    // panel's orientation first. Two quarter turns in a row are one turn by their sum.
    let turn = (rotation % 360 + info.rotation_offset % 360) % 360;
    if info.format == ImageFormat::Jpeg && turn.is_multiple_of(90) {
        let (pixels, w, h) =
            rotate_rgba(pm.data(), pm.width() as usize, pm.height() as usize, turn);
        let data = crate::encode_jpeg_raw(
            &pixels,
            w as u32,
            h as u32,
            jpeg_encoder::ColorType::Rgba,
            info.max_bytes,
            memo,
        )?;
        return Ok(EncodedImage {
            format: info.format,
            width: w as u32,
            height: h as u32,
            data,
        });
    }
    let mut img = RgbImage::new(pm.width(), pm.height());
    let data = pm.data();
    for (i, dst) in img.pixels_mut().enumerate() {
        dst.0 = [data[i * 4], data[i * 4 + 1], data[i * 4 + 2]];
    }
    encode(
        info,
        &rotate(rotate(img, rotation), info.rotation_offset % 360),
    )
}

/// Premultiplied upright pixmap -> rotated into native orientation -> unpremultiplied RGBA PNG.
pub(crate) fn encode_overlay_png(
    info: &DisplayInfo,
    rotation: u16,
    pm: &Pixmap,
    max_bytes: Option<u32>,
) -> Result<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    use image::ImageEncoder;

    let turn = (rotation % 360 + info.rotation_offset % 360) % 360;
    let (premul, w, h) = rotate_rgba(pm.data(), pm.width() as usize, pm.height() as usize, turn);
    let mut rgba = vec![0u8; premul.len()];
    for (src, dst) in premul
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[3];
        if a == 0 {
            continue;
        }
        if a == 255 {
            *dst = *src;
        } else {
            let a32 = u32::from(a);
            let half = a32 / 2;
            dst[0] = ((u32::from(src[0]) * 255 + half) / a32).min(255) as u8;
            dst[1] = ((u32::from(src[1]) * 255 + half) / a32).min(255) as u8;
            dst[2] = ((u32::from(src[2]) * 255 + half) / a32).min(255) as u8;
            dst[3] = a;
        }
    }

    let mut last = 0usize;
    let mut out = Vec::with_capacity(256 * 1024);
    for (comp, filt) in [
        (CompressionType::Fast, PngFilter::Sub),
        (CompressionType::Default, PngFilter::Adaptive),
        (CompressionType::Best, PngFilter::Adaptive),
    ] {
        out.clear();
        PngEncoder::new_with_quality(&mut out, comp, filt)
            .write_image(&rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8)
            .map_err(|e| RenderError::Decode(e.to_string()))?;
        match max_bytes {
            Some(max) if out.len() > max as usize => last = out.len(),
            _ => return Ok(out),
        }
    }
    Err(RenderError::TooLarge {
        size: last,
        max: max_bytes.unwrap_or(0),
    })
}

/// Draws and caches the frames of one gauge on one panel.
pub struct GaugeRenderer {
    info: DisplayInfo,
    params: GaugeParams,
    rotation: u16,
    backdrop: Backdrop,
    cache: GaugeCache,
    renders: usize,
}

impl GaugeRenderer {
    pub fn new(info: &DisplayInfo, params: GaugeParams, rotation: u16) -> Result<Self> {
        check_args(info, rotation)?;
        // Same geometry as media: the viewer sees `fit` after the panel offset; the user's own
        // rotation turns the upright picture.
        let size = upright_size(info, rotation);
        let backdrop = Backdrop::new(
            info,
            size,
            params.background.as_deref(),
            params.background_color,
        )?;
        Ok(Self {
            info: info.clone(),
            params,
            rotation,
            backdrop,
            cache: GaugeCache::new(GAUGE_CACHE_CAP),
            renders: 0,
        })
    }

    /// Number of background frames (1 unless the background is an animated GIF).
    pub fn frame_count(&self) -> usize {
        self.backdrop.len()
    }

    /// How long background frame `idx` stays on screen (zero for a still background).
    pub fn frame_delay(&self, idx: usize) -> Duration {
        self.backdrop.delay(idx)
    }

    /// Cached frame for `key` over the first background frame.
    pub fn frame(&mut self, key: GaugeKey) -> Result<Arc<EncodedImage>> {
        self.frame_at(key, 0)
    }

    /// Cached frame for `key` over background frame `idx`; draws and encodes it on a miss.
    pub fn frame_at(&mut self, key: GaugeKey, idx: usize) -> Result<Arc<EncodedImage>> {
        let idx = idx % self.backdrop.len();
        if let Some(hit) = self.cache.get(&(key, idx)) {
            return Ok(hit);
        }
        let frame = Arc::new(self.render_uncached(key, idx)?);
        self.renders += 1;
        self.cache.put((key, idx), Arc::clone(&frame));
        Ok(frame)
    }

    /// How many frames were actually drawn (cache misses).
    pub fn renders(&self) -> usize {
        self.renders
    }

    pub fn cached_frames(&self) -> usize {
        self.cache.len()
    }

    fn render_uncached(&self, key: GaugeKey, idx: usize) -> Result<EncodedImage> {
        let mut pm = self.backdrop.frame(idx).clone();
        match self.params.style.as_str() {
            "minimal" => draw_minimal(&mut pm, &self.params, key),
            _ => draw_ring(&mut pm, &self.params, key),
        }
        finish_frame(
            &self.info,
            self.rotation,
            &pm,
            &crate::QualityMemo::default(),
        )
    }
}

/// One-shot render without cache (also used by plugin tooling and the tests).
pub fn render_gauge(
    info: &DisplayInfo,
    params: &GaugeParams,
    rotation: u16,
    reading: Option<(f32, SensorUnit)>,
) -> Result<EncodedImage> {
    GaugeRenderer::new(info, params.clone(), rotation)?
        .render_uncached(GaugeKey::from_reading(reading), 0)
}

/// Upright pixmap -> RGB image, optionally downscaled (never upscaled) with `Lanczos3`.
fn upright_rgb(pm: &Pixmap, max_edge: Option<u32>) -> RgbImage {
    let mut img = RgbImage::new(pm.width(), pm.height());
    let d = pm.data();
    for (i, dst) in img.pixels_mut().enumerate() {
        dst.0 = [d[i * 4], d[i * 4 + 1], d[i * 4 + 2]];
    }
    if let Some(edge) = max_edge {
        let cur_max = pm.width().max(pm.height());
        let cap = edge.max(16);
        if cur_max > cap {
            let scale = f64::from(cap) / f64::from(cur_max);
            let (w, h) = (
                ((f64::from(pm.width()) * scale).round() as u32).max(1),
                ((f64::from(pm.height()) * scale).round() as u32).max(1),
            );
            img = image::imageops::resize(&img, w, h, FilterType::Lanczos3);
        }
    }
    img
}

/// Upright pixmap -> JPEG whose longer edge is at most `max_edge` (live previews in the UI).
pub(crate) fn upright_jpeg(pm: &Pixmap, max_edge: u32) -> Result<Vec<u8>> {
    let img = upright_rgb(pm, Some(max_edge));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut std::io::Cursor::new(&mut out), 85)
        .encode_image(&img)
        .map_err(|e| RenderError::Decode(e.to_string()))?;
    Ok(out)
}

/// Upright pixmap -> lossless PNG (at native size, or downscaled with `Lanczos3` if `max_edge` is smaller).
pub(crate) fn upright_png(pm: &Pixmap, max_edge: Option<u32>) -> Result<Vec<u8>> {
    use image::ImageEncoder as _;
    let img = upright_rgb(pm, max_edge);
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    )
    .write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| RenderError::Decode(e.to_string()))?;
    Ok(out)
}

/// Small upright JPEG of a gauge as the viewer sees it (rotation and panel offset decide the
/// aspect ratio, the picture itself is never turned). Uses the first frame of an animated background.
pub fn preview_gauge_jpeg(
    info: &DisplayInfo,
    params: &GaugeParams,
    rotation: u16,
    reading: Option<(f32, SensorUnit)>,
    max_edge: u32,
) -> Result<Vec<u8>> {
    check_args(info, rotation)?;
    let mut pm = Backdrop::still(
        upright_size(info, rotation),
        params.background.as_deref(),
        params.background_color,
    )?
    .frame(0)
    .clone();
    let key = GaugeKey::from_reading(reading);
    match params.style.as_str() {
        "minimal" => draw_minimal(&mut pm, params, key),
        _ => draw_ring(&mut pm, params, key),
    }
    upright_jpeg(&pm, max_edge)
}

// ------------------------------------------------------------------------------------------
// Drawing
// ------------------------------------------------------------------------------------------

pub(crate) fn color(c: Rgb, a: u8) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, a)
}

pub(crate) fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

pub(crate) fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Rgb::new(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

/// Position of the value on the scale, 0..=1.
fn fraction(p: &GaugeParams, key: GaugeKey) -> Option<f32> {
    key.bucket
        .map(|b| ((b as f32 - p.min) / (p.max - p.min)).clamp(0.0, 1.0))
}

pub(crate) fn round_stroke(width: f32) -> Stroke {
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

/// Text of the big number: the rounded value, with `℃`, `%` or `W` attached (RPM and the other
/// units go to the sub label), `--` without a reading.
pub(crate) fn value_text(key: GaugeKey) -> String {
    match key.bucket {
        None => "--".to_owned(),
        Some(_) => match key.unit {
            1 | 3 | 4 => format!("{}{}", key.formatted_number(), key.unit_text()),
            _ => key.formatted_number(),
        },
    }
}

/// Sub label derived from the unit: `TEMP`, `LOAD`, `RPM`, `POWER`, `MHZ`, `MB`.
pub(crate) fn auto_sublabel(key: GaugeKey) -> &'static str {
    match key.unit {
        1 => "TEMP",
        2 => "RPM",
        3 => "LOAD",
        4 => "POWER",
        5 => "MHZ",
        6 => "MB",
        _ => "",
    }
}

/// Fallback end color of a gradient: shift the hue by 45 degrees (towards blue/violet for cool
/// colors, towards purple for pinks) and make it bright.
pub(crate) fn derive_end(c: Rgb) -> Rgb {
    let (r, g, b) = (
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    #[allow(clippy::float_cmp, reason = "max is one of r/g/b exactly")]
    let mut h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max <= 0.0 { 0.0 } else { d / max };
    let (s, v) = (
        if s < 0.05 { s } else { (s * 0.95).max(0.45) },
        max.max(0.9),
    );
    h = (if h >= 250.0 { h - 45.0 } else { h + 45.0 }).rem_euclid(360.0);
    let (c_, hp) = (v * s, h / 60.0);
    let x = c_ * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c_, x, 0.0),
        1 => (x, c_, 0.0),
        2 => (0.0, c_, x),
        3 => (0.0, x, c_),
        4 => (x, 0.0, c_),
        _ => (c_, 0.0, x),
    };
    let m = v - c_;
    let q = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb::new(q(r1), q(g1), q(b1))
}

/// Dark saturated base ring under the gradient arc.
pub(crate) fn track_color(end: Rgb) -> Rgb {
    end.scale(0.24)
}

/// Fill a signed-distance shape: `f(x, y)` gives the distance to the shape's edge in pixels
/// (negative inside) and its color; the edge is anti-aliased over one pixel.
fn fill_sdf(
    pm: &mut Pixmap,
    bbox: (f32, f32, f32, f32),
    opacity: f32,
    f: impl Fn(f32, f32) -> (f32, Rgb),
) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (x0, y0) = (
        (bbox.0.floor() as i32).max(0),
        (bbox.1.floor() as i32).max(0),
    );
    let (x1, y1) = ((bbox.2.ceil() as i32).min(w), (bbox.3.ceil() as i32).min(h));
    let data = pm.data_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let (sd, c) = f(x as f32 + 0.5, y as f32 + 0.5);
            let a = (0.5 - sd).clamp(0.0, 1.0) * opacity;
            if a <= 0.0 {
                continue;
            }
            let i = (y as usize * w as usize + x as usize) * 4;
            let blend =
                |dst: u8, src: u8| (f32::from(src) * a + f32::from(dst) * (1.0 - a)).round() as u8;
            data[i] = blend(data[i], c.r);
            data[i + 1] = blend(data[i + 1], c.g);
            data[i + 2] = blend(data[i + 2], c.b);
            data[i + 3] = (255.0 * a + f32::from(data[i + 3]) * (1.0 - a)).round() as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sweep_arc(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    thick: f32,
    start_angle: f32,
    max_sweep: f32,
    frac: f32,
    from: Rgb,
    to: Rgb,
) {
    use std::f32::consts::TAU;
    let sweep = frac.clamp(0.0, 1.0) * max_sweep.clamp(0.0, TAU);
    if sweep <= 0.0 {
        return;
    }
    let closed = sweep >= TAU - 1e-3;
    let half = thick / 2.0;
    let cap = |a: f32| (cx + r * a.cos(), cy + r * a.sin());
    let (c0, c1) = (cap(start_angle), cap(start_angle + sweep));
    let ext = r + half + 1.0;
    fill_sdf(pm, (cx - ext, cy - ext, cx + ext, cy + ext), 1.0, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let band = ((dx * dx + dy * dy).sqrt() - r).abs() - half;
        // Farther than half a pixel from the band: transparent whatever the angle is (the
        // caps lie on the band's centerline, so they are never closer).
        if band >= 0.5 {
            return (band, from);
        }
        if closed && from == to {
            return (band, from);
        }
        let rel = (dy.atan2(dx) - start_angle).rem_euclid(TAU);
        if closed {
            return (band, lerp(from, to, rel / TAU));
        }
        if rel <= sweep {
            return (band, lerp(from, to, rel / sweep));
        }
        let (d0, d1) = ((x - c0.0).hypot(y - c0.1), (x - c1.0).hypot(y - c1.1));
        if d0 < d1 {
            (d0 - half, from)
        } else {
            (d1 - half, to)
        }
    });
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn sweep_ring(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    thick: f32,
    frac: f32,
    from: Rgb,
    to: Rgb,
) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    sweep_arc(pm, cx, cy, r, thick, -FRAC_PI_2, TAU, frac, from, to);
}

/// Horizontal pill from `x0` to `x1` (outer edges) centered on `cy`, with a gradient from `from` to `to`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pill(
    pm: &mut Pixmap,
    x0: f32,
    x1: f32,
    cy: f32,
    h: f32,
    from: Rgb,
    to: Rgb,
    opacity: f32,
) {
    let half = h / 2.0;
    let (a, b) = (x0 + half, (x1 - half).max(x0 + half));
    fill_sdf(
        pm,
        (x0 - 1.0, cy - half - 1.0, x1 + 1.0, cy + half + 1.0),
        opacity,
        |x, y| {
            let nx = x.clamp(a, b);
            (
                (x - nx).hypot(y - cy) - half,
                lerp(from, to, ((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0)),
            )
        },
    );
}

/// `c` with its alpha scaled by `a` (0..=1).
pub(crate) fn text_color_alpha(c: Rgb, a: f32) -> Color {
    color(c, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Draw `text` horizontally centered on `cx`, glyph tops at `top`, glyph height `h` pixels.
pub(crate) fn centered(pm: &mut Pixmap, text: &str, cx: f32, top: f32, h: f32, c: Color) {
    font::draw_text_centered(pm, text, cx, top + h / 2.0, h / 0.72, c, false);
}

/// Big bold value (`67°C`, `11%`, `980`) centered on (`cx`, `cy`); the glyphs are about `h` pixels
/// high and shrink so that the text fits `max_w`.
pub(crate) fn value_big(
    pm: &mut Pixmap,
    key: GaugeKey,
    cx: f32,
    cy: f32,
    h: f32,
    max_w: f32,
    c: Color,
) {
    let text = value_text(key);
    let px = font::fit_px(&text, h / 0.72, max_w, true);
    font::draw_text_centered(pm, &text, cx, cy, px, c, true);
}

/// Text colors of a ring.
#[derive(Clone, Copy)]
pub(crate) struct RingLook<'a> {
    pub accent: Rgb,
    pub end: Rgb,
    pub text: Rgb,
    pub label: &'a str,
    /// `None` = derived from the unit.
    pub sublabel: Option<&'a str>,
}

fn draw_ring(pm: &mut Pixmap, p: &GaugeParams, key: GaugeKey) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let look = RingLook {
        accent: p.accent,
        end: p.accent_end,
        text: p.text_color,
        label: &p.label,
        sublabel: p.sublabel.as_deref(),
    };
    ring_widget(
        pm,
        w / 2.0,
        h / 2.0,
        w.min(h) / 2.0,
        fraction(p, key),
        look,
        key,
    );
}

/// Parameters for [`draw_ring_custom`] (used by both [`ring_widget`] and canvas ring layers).
#[derive(Clone, Copy)]
pub(crate) struct RingCustom<'a> {
    pub style: zerorgb_core::display::RingStyle,
    pub accent: Rgb,
    pub end: Rgb,
    pub track: Rgb,
    pub text: Rgb,
    pub thickness: f32,
    pub font: zerorgb_core::display::FontFamily,
    pub bold: bool,
    pub label: &'a str,
    pub sublabel: Option<&'a str>,
}

/// Draw a ring or 270-degree arc widget centered on (`cx`, `cy`) inside half-size `r`.
pub(crate) fn draw_ring_custom(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    frac: Option<f32>,
    c: RingCustom<'_>,
    key: GaugeKey,
) {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
    use zerorgb_core::display::RingStyle;

    let outer = r * 0.88;
    let thick = r * c.thickness;
    let mid = outer - thick / 2.0;
    let (start_angle, max_sweep) = match c.style {
        RingStyle::Full => (-FRAC_PI_2, TAU),
        RingStyle::Arc => (3.0 * FRAC_PI_4, 3.0 * FRAC_PI_2),
        // Drawn by `draw_minimal_at`; a full ring is the safe fallback for direct callers.
        RingStyle::Minimal => (-FRAC_PI_2, TAU),
    };
    sweep_arc(
        pm,
        cx,
        cy,
        mid,
        thick,
        start_angle,
        max_sweep,
        1.0,
        c.track,
        c.track,
    );
    if let Some(frac) = frac.filter(|f| *f > 0.0) {
        sweep_arc(
            pm,
            cx,
            cy,
            mid,
            thick,
            start_angle,
            max_sweep,
            frac,
            c.accent,
            c.end,
        );
    }
    let inner_w = (outer - thick) * 1.55;
    font::draw_text_centered_family(
        pm,
        c.label,
        cx,
        cy - 0.34 * r,
        font::fit_px_family(c.label, r * 0.19, inner_w, c.font, true),
        text_color_alpha(c.text, 0.75),
        c.font,
        true,
    );
    let txt = value_text(key);
    let v_px = font::fit_px_family(&txt, r * 0.34, inner_w, c.font, c.bold);
    font::draw_text_tabular_centered(
        pm,
        &txt,
        cx,
        cy + 0.02 * r,
        v_px,
        color(c.text, 255),
        c.font,
        c.bold,
    );
    let sub = c
        .sublabel
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| auto_sublabel(key));
    font::draw_text_centered_family(
        pm,
        sub,
        cx,
        cy + 0.38 * r,
        font::fit_px_family(sub, r * 0.16, inner_w, c.font, false),
        text_color_alpha(c.text, 0.6),
        c.font,
        false,
    );
}

/// L-Connect style dial inside a square of half size `r` centered on (`cx`, `cy`): a thick
/// 360 degree ring (dark track plus gradient arc from 12 o'clock, clockwise) with the label above,
/// the huge value in the middle and the sub label below.
pub(crate) fn ring_widget(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    frac: Option<f32>,
    look: RingLook<'_>,
    key: GaugeKey,
) {
    draw_ring_custom(
        pm,
        cx,
        cy,
        r,
        frac,
        RingCustom {
            style: zerorgb_core::display::RingStyle::Full,
            accent: look.accent,
            end: look.end,
            track: track_color(look.end),
            text: look.text,
            thickness: 0.25,
            font: zerorgb_core::display::FontFamily::Sans,
            bold: true,
            label: look.label,
            sublabel: look.sublabel,
        },
        key,
    );
}

fn draw_minimal(pm: &mut Pixmap, p: &GaugeParams, key: GaugeKey) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    draw_minimal_at(
        pm,
        w / 2.0,
        h / 2.0,
        w.min(h),
        key,
        fraction(p, key),
        &p.label,
        p.text_color,
        p.accent,
        p.accent_end,
    );
}

/// The "minimal" gauge (big value, thin bar, label) centered on (`cx`, `cy`) inside a square of
/// side `s`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_minimal_at(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    s: f32,
    key: GaugeKey,
    frac: Option<f32>,
    label: &str,
    text_color: Rgb,
    accent: Rgb,
    accent_end: Rgb,
) {
    value_big(
        pm,
        key,
        cx,
        cy - s * 0.10,
        s * 0.40,
        s * 0.80,
        color(text_color, 255),
    );
    let bar_w = s * 0.56;
    let bar_h = s * 0.045;
    let y = cy + s * 0.20;
    pill(
        pm,
        cx - bar_w / 2.0,
        cx + bar_w / 2.0,
        y,
        bar_h,
        track_color(accent_end),
        track_color(accent_end),
        1.0,
    );
    if let Some(frac) = frac.filter(|f| *f > 0.0) {
        let end = cx - bar_w / 2.0 + bar_w * frac;
        pill(
            pm,
            cx - bar_w / 2.0,
            end.max(cx - bar_w / 2.0 + bar_h),
            y,
            bar_h,
            accent,
            accent_end,
            1.0,
        );
    }
    centered(
        pm,
        label,
        cx,
        cy + s * 0.31,
        s * 0.075,
        text_color_alpha(text_color, 0.65),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerorgb_core::display::{DisplayShape, ImageFormat};

    fn info(w: u32, h: u32, shape: DisplayShape) -> DisplayInfo {
        DisplayInfo {
            id: "lcd".into(),
            name: "LCD".into(),
            width: w,
            height: h,
            shape,
            format: ImageFormat::Jpeg,
            max_fps: 20,
            max_bytes: Some(60_000),
            has_brightness: false,
            keepalive_ms: None,
            rotation_offset: 0,
            layers: None,
        }
    }

    fn params(style: &str) -> GaugeParams {
        GaugeParams::new(
            style,
            "gpu0:temp",
            None,
            0.0,
            100.0,
            Rgb::new(0, 229, 255),
            Rgb::new(11, 13, 18),
            None,
        )
        .unwrap()
    }

    #[allow(
        clippy::unnecessary_wraps,
        reason = "matches render_gauge's reading argument"
    )]
    fn rd(v: f32) -> Option<(f32, SensorUnit)> {
        Some((v, SensorUnit::Celsius))
    }

    #[test]
    fn styles_render_valid_jpegs_that_differ_by_value() {
        for (w, h, shape) in [
            (400, 400, DisplayShape::Circle),
            (320, 320, DisplayShape::Circle),
            (480, 272, DisplayShape::Rect),
        ] {
            let i = info(w, h, shape);
            for style in GAUGE_STYLES {
                let p = params(style);
                let a = render_gauge(&i, &p, 0, rd(20.0)).unwrap();
                let b = render_gauge(&i, &p, 0, rd(80.0)).unwrap();
                let n = render_gauge(&i, &p, 0, None).unwrap();
                for f in [&a, &b, &n] {
                    assert_eq!((f.width, f.height), (w, h));
                    assert_eq!(&f.data[..2], &[0xFF, 0xD8], "{style} {w}x{h}");
                    assert!(
                        f.data.len() <= 60_000,
                        "{style} {w}x{h}: {} bytes",
                        f.data.len()
                    );
                }
                assert_ne!(a.data, b.data, "{style} {w}x{h}");
                assert_ne!(a.data, n.data, "{style} {w}x{h}");
                assert_ne!(b.data, n.data, "{style} {w}x{h}");
            }
        }
    }

    #[test]
    fn rotation_and_offset_change_the_frame_and_keep_the_size() {
        let mut i = info(400, 300, DisplayShape::Rect);
        let p = params("ring");
        let up = render_gauge(&i, &p, 0, rd(50.0)).unwrap();
        let turned = render_gauge(&i, &p, 180, rd(50.0)).unwrap();
        assert_ne!(up.data, turned.data);
        i.rotation_offset = 90;
        let off = render_gauge(&i, &p, 90, rd(50.0)).unwrap();
        assert_eq!((off.width, off.height), (400, 300));
    }

    #[test]
    fn cache_hits_the_same_integer_and_evicts_the_oldest() {
        let mut r =
            GaugeRenderer::new(&info(160, 160, DisplayShape::Circle), params("ring"), 0).unwrap();
        let a = r.frame(GaugeKey::from_reading(rd(45.0))).unwrap();
        let b = r.frame(GaugeKey::from_reading(rd(45.2))).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(r.renders(), 1);
        r.frame(GaugeKey::from_reading(rd(46.0))).unwrap();
        assert_eq!(r.renders(), 2);
        for v in 0..200 {
            r.frame(GaugeKey::from_reading(rd(v as f32))).unwrap();
        }
        assert_eq!(r.cached_frames(), GAUGE_CACHE_CAP);
    }

    #[test]
    fn ring_is_a_full_gradient_dial_with_real_text() {
        let i = info(400, 400, DisplayShape::Circle);
        let p = params("ring");
        let low = render_gauge(&i, &p, 0, rd(5.0)).unwrap();
        let high = render_gauge(&i, &p, 0, rd(95.0)).unwrap();
        assert_ne!(low.data, high.data);
        // Custom colors and sub label change the picture.
        let custom = params("ring").with_look(
            Some(Rgb::new(255, 0, 200)),
            Rgb::new(255, 230, 0),
            Some("CORE"),
        );
        assert_ne!(
            render_gauge(&i, &custom, 0, rd(60.0)).unwrap().data,
            render_gauge(&i, &p, 0, rd(60.0)).unwrap().data
        );
        assert_eq!(custom.sublabel.as_deref(), Some("CORE"));
        assert_eq!(auto_sublabel(GaugeKey::from_reading(rd(1.0))), "TEMP");
        assert_eq!(
            auto_sublabel(GaugeKey::from_reading(Some((1.0, SensorUnit::Rpm)))),
            "RPM"
        );
        assert_eq!(value_text(GaugeKey::from_reading(rd(67.2))), "67℃");
        assert!(!value_text(GaugeKey::from_reading(rd(67.2))).contains("°C"));
        assert!(!GaugeKey::from_reading(rd(67.2)).unit_text().contains("°C"));
        assert_eq!(
            value_text(GaugeKey::from_reading(Some((980.0, SensorUnit::Rpm)))),
            "980"
        );
        assert_eq!(value_text(GaugeKey::NONE), "--");
    }

    #[test]
    fn sweep_ring_paints_only_the_swept_part_with_a_gradient() {
        let mut pm = Pixmap::new(200, 200).unwrap();
        sweep_ring(
            &mut pm,
            100.0,
            100.0,
            80.0,
            20.0,
            0.5,
            Rgb::new(255, 0, 0),
            Rgb::new(0, 0, 255),
        );
        let px = |x: usize, y: usize| {
            let d = pm.data();
            (
                d[(y * 200 + x) * 4],
                d[(y * 200 + x) * 4 + 2],
                d[(y * 200 + x) * 4 + 3],
            )
        };
        // Right side (3 o'clock, a quarter turn in) is painted and mixes red and blue; left side is empty.
        let (r, b, a) = px(180, 100);
        assert!(a > 250 && r > 80 && b > 80, "{r} {b} {a}");
        assert_eq!(px(20, 100).2, 0);
        // The start at 12 o'clock is nearly pure red, the end at 6 o'clock nearly pure blue.
        let (r0, b0, _) = px(100, 22);
        let (r1, b1, _) = px(100, 178);
        assert!(
            r0 > 200 && b0 < 60 && r1 < 60 && b1 > 200,
            "{r0} {b0} {r1} {b1}"
        );
    }

    #[test]
    fn derived_end_color_differs_from_the_accent() {
        for c in [
            Rgb::new(0, 229, 255),
            Rgb::new(255, 80, 200),
            Rgb::new(120, 255, 0),
            Rgb::WHITE,
        ] {
            let e = derive_end(c);
            if c != Rgb::WHITE {
                assert_ne!(e, c);
            }
        }
    }
    #[test]
    fn labels_and_validation() {
        assert_eq!(default_gauge_label("gpu0:temp"), "GPU");
        assert_eq!(default_gauge_label("system:cpu.load"), "CPU");
        assert_eq!(default_gauge_label("device:x/y:coolant"), "COOLANT");
        assert_eq!(default_gauge_label("foo:bar_baz"), "BARBAZ");
        assert!(
            GaugeParams::new("nope", "a", None, 0.0, 1.0, Rgb::WHITE, Rgb::BLACK, None).is_err()
        );
        assert!(
            GaugeParams::new("ring", "a", None, 5.0, 5.0, Rgb::WHITE, Rgb::BLACK, None).is_err()
        );
    }

    /// Writes sample frames for eyeballing: `ZERORGB_GAUGE_DUMP=<dir> cargo test -p zerorgb-display dump -- --ignored`.
    #[test]
    #[ignore = "writes sample frames; set ZERORGB_GAUGE_DUMP"]
    fn dump_gauges() {
        let Some(dir) = std::env::var_os("ZERORGB_GAUGE_DUMP") else {
            return;
        };
        let i = info(400, 400, DisplayShape::Circle);
        for style in GAUGE_STYLES {
            for (n, r) in [
                ("cpu", Some((53.0, SensorUnit::Celsius))),
                ("hot", Some((93.0, SensorUnit::Percent))),
                ("rpm", Some((1850.0, SensorUnit::Rpm))),
                ("none", None),
            ] {
                let f = render_gauge(&i, &params(style), 0, r).unwrap();
                std::fs::write(
                    std::path::Path::new(&dir).join(format!("{style}-{n}.jpg")),
                    &f.data,
                )
                .unwrap();
            }
        }
    }

    #[test]
    fn every_glyph_draws_without_panicking() {
        let mut pm = Pixmap::new(400, 60).unwrap();
        crate::glyphs::draw_text(
            &mut pm,
            "0123456789 .-%°ABCDEFGHIJKLMNOPQRSTUVWXYZ",
            2.0,
            10.0,
            2.0,
            Color::WHITE,
        );
        assert!(pm.data().iter().any(|&b| b != 0));
    }
}

#[cfg(test)]
mod gif_tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, RgbaImage};
    use zerorgb_core::display::{DisplayShape, ImageFormat};

    /// Writes an in-memory-built animated GIF of `n` frames (each a different gray) to a temp file.
    fn write_gif(name: &str, n: u32, delay_ms: u32) -> PathBuf {
        let path = std::env::temp_dir().join(format!("zerorgb-{name}-{}.gif", std::process::id()));
        let mut enc = GifEncoder::new(std::fs::File::create(&path).unwrap());
        for i in 0..n {
            let v = (i * 255 / n.max(1)) as u8;
            let img = RgbaImage::from_pixel(32, 32, image::Rgba([v, 255 - v, 90, 255]));
            enc.encode_frame(Frame::from_parts(
                img,
                0,
                0,
                Delay::from_numer_denom_ms(delay_ms, 1),
            ))
            .unwrap();
        }
        path
    }

    fn info() -> DisplayInfo {
        DisplayInfo {
            id: "lcd".into(),
            name: "LCD".into(),
            width: 200,
            height: 200,
            shape: DisplayShape::Circle,
            format: ImageFormat::Jpeg,
            max_fps: 30,
            max_bytes: Some(60_000),
            has_brightness: false,
            keepalive_ms: None,
            rotation_offset: 0,
            layers: None,
        }
    }

    fn renderer(path: &std::path::Path) -> GaugeRenderer {
        let p = GaugeParams::new(
            "ring",
            "gpu0:temp",
            None,
            0.0,
            100.0,
            Rgb::new(0, 229, 255),
            Rgb::BLACK,
            path.to_str(),
        )
        .unwrap();
        GaugeRenderer::new(&info(), p, 0).unwrap()
    }

    #[test]
    fn animated_background_yields_distinct_frames_within_the_limit() {
        let small = write_gif("gauge-small", 5, 100);
        let mut r = renderer(&small);
        assert_eq!(r.frame_count(), 5);
        let key = GaugeKey::from_reading(Some((50.0, SensorUnit::Celsius)));
        let frames: Vec<_> = (0..5).map(|i| r.frame_at(key, i).unwrap()).collect();
        for f in &frames {
            assert_eq!(&f.data[..2], &[0xFF, 0xD8]);
        }
        assert_ne!(frames[0].data, frames[1].data);
        assert_ne!(frames[1].data, frames[4].data);
        assert!(r.frame_delay(0) >= Duration::from_millis(83));
        // Wraps around; the loop's second lap comes from the cache.
        let renders = r.renders();
        assert!(Arc::ptr_eq(&frames[0], &r.frame_at(key, 5).unwrap()));
        assert_eq!(r.renders(), renders);

        // 150 frames are thinned to the limit.
        let big = write_gif("gauge-big", 150, 100);
        let r = renderer(&big);
        assert!(
            r.frame_count() > 1 && r.frame_count() <= MAX_BACKGROUND_FRAMES,
            "{}",
            r.frame_count()
        );

        // 50 fps source: capped to ~12 fps, so far fewer frames than the source has.
        let fast = write_gif("gauge-fast", 40, 20);
        let r = renderer(&fast);
        assert!(
            r.frame_count() < 40 && r.frame_count() > 1,
            "{}",
            r.frame_count()
        );
        assert!(r.frame_delay(0) >= Duration::from_millis(80));
        for p in [small, big, fast] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn a_still_background_has_one_frame() {
        let one = write_gif("gauge-one", 1, 100);
        assert_eq!(renderer(&one).frame_count(), 1);
        let _ = std::fs::remove_file(one);
    }
}

#[cfg(test)]
mod sweep_arc_tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

    /// The arc as it was drawn before the shortcuts for pixels outside the band.
    #[allow(clippy::too_many_arguments)]
    fn reference(
        pm: &mut Pixmap,
        (cx, cy, r, thick): (f32, f32, f32, f32),
        (start_angle, max_sweep, frac): (f32, f32, f32),
        from: Rgb,
        to: Rgb,
    ) {
        let sweep = frac.clamp(0.0, 1.0) * max_sweep.clamp(0.0, TAU);
        if sweep <= 0.0 {
            return;
        }
        let closed = sweep >= TAU - 1e-3;
        let half = thick / 2.0;
        let cap = |a: f32| (cx + r * a.cos(), cy + r * a.sin());
        let (c0, c1) = (cap(start_angle), cap(start_angle + sweep));
        let ext = r + half + 1.0;
        fill_sdf(pm, (cx - ext, cy - ext, cx + ext, cy + ext), 1.0, |x, y| {
            let (dx, dy) = (x - cx, y - cy);
            let band = ((dx * dx + dy * dy).sqrt() - r).abs() - half;
            let rel = (dy.atan2(dx) - start_angle).rem_euclid(TAU);
            if closed {
                return (band, lerp(from, to, rel / TAU));
            }
            if rel <= sweep {
                return (band, lerp(from, to, rel / sweep));
            }
            let (d0, d1) = ((x - c0.0).hypot(y - c0.1), (x - c1.0).hypot(y - c1.1));
            if d0 < d1 {
                (d0 - half, from)
            } else {
                (d1 - half, to)
            }
        });
    }

    #[test]
    fn skipping_pixels_outside_the_band_changes_nothing() {
        let (a, b) = (Rgb::new(0, 229, 255), Rgb::new(13, 49, 255));
        for (size, r, thick) in [
            (120u32, 40.0f32, 12.0f32),
            (400, 150.7, 50.0),
            (321, 90.3, 9.5),
        ] {
            for (start, max) in [(-FRAC_PI_2, TAU), (3.0 * FRAC_PI_4, 3.0 * FRAC_PI_2)] {
                for frac in [0.0, 0.03, 0.37, 0.5, 0.999, 1.0] {
                    for (from, to) in [(a, b), (a, a)] {
                        let c = size as f32 / 2.0 + 0.3;
                        let mut want = Pixmap::new(size, size).unwrap();
                        want.fill(tiny_skia::Color::from_rgba8(11, 13, 18, 255));
                        let mut got = want.clone();
                        reference(&mut want, (c, c, r, thick), (start, max, frac), from, to);
                        sweep_arc(&mut got, c, c, r, thick, start, max, frac, from, to);
                        assert_eq!(want.data(), got.data(), "size {size} frac {frac}");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod rotate_rgba_tests {
    use super::*;

    #[test]
    fn matches_the_image_crate_turns() {
        for (w, h) in [(5usize, 3usize), (70, 33), (33, 70)] {
            let rgb = RgbImage::from_fn(w as u32, h as u32, |x, y| {
                image::Rgb([(x * 7 + y) as u8, (y * 5) as u8, (x ^ y) as u8])
            });
            let rgba: Vec<u8> = rgb
                .pixels()
                .flat_map(|p| [p.0[0], p.0[1], p.0[2], 255])
                .collect();
            for deg in [0u16, 90, 180, 270] {
                let want = rotate(rgb.clone(), deg);
                let (got, gw, gh) = rotate_rgba(&rgba, w, h, deg);
                assert_eq!((gw as u32, gh as u32), want.dimensions(), "{w}x{h} {deg}");
                let got_rgb: Vec<u8> = got
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect();
                assert_eq!(got_rgb, want.as_raw().as_slice(), "{w}x{h} {deg}");
            }
        }
    }
}
