//! User-composed layered canvas: images (including animated GIFs), text, and live sensor values,
//! composited bottom-to-top with `tiny-skia` and `ab_glyph` text.

use crate::font;
use crate::gauge::{
    color, finish_frame, upright_jpeg, upright_size, FrameCache, GaugeKey, GAUGE_CACHE_CAP,
    MAX_BACKGROUND_FRAMES,
};
use crate::{
    check_args, fit_rgba_image, open_rgba_source, RenderError, Result, DEFAULT_GIF_DELAY,
    MIN_GIF_DELAY,
};
use image::imageops::FilterType;
use image::RgbaImage;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tiny_skia::{Pixmap, PixmapPaint, Transform};
use zerorgb_core::display::{
    CanvasLayer, CanvasLayerKind, DisplayInfo, EncodedImage, FitMode, TextAlign, CANVAS_MAX_LAYERS,
};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;

const MAX_TIMELINE_FRAMES: usize = 120;
const MAX_TIMELINE_SECS: f64 = 10.0;
const MAX_CANVAS_FPS: u32 = 30;

/// Everything that decides how a canvas looks except the live sensor readings.
#[derive(Debug, Clone, PartialEq)]
pub struct CanvasParams {
    pub background_color: Rgb,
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
        }
        Ok(Self {
            background_color,
            layers,
        })
    }

    /// Sensor keys of all visible sensor layers, in layer order.
    pub fn sensors(&self) -> Vec<String> {
        self.layers
            .iter()
            .filter(|l| l.visible)
            .filter_map(|l| match &l.kind {
                CanvasLayerKind::Sensor { sensor, .. } => Some(sensor.trim().to_owned()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect()
    }
}

/// What a canvas frame depends on: the quantized reading of every visible sensor layer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanvasKey {
    pub slots: Vec<GaugeKey>,
}

impl CanvasKey {
    pub fn new(slots: Vec<GaugeKey>) -> Self {
        Self { slots }
    }
}

type CanvasCache = FrameCache<(CanvasKey, usize)>;

struct ImageLayerFrames {
    /// `(pixmap, start_time)` pairs for this layer. Non-empty.
    frames: Vec<(Pixmap, Duration)>,
    total_duration: Duration,
}

enum PreparedKind {
    Image(ImageLayerFrames),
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
}

struct PreparedLayer {
    kind: PreparedKind,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rotation: f32,
    opacity: f32,
}

/// Draws and caches the frames of one custom canvas on one screen.
pub struct CanvasRenderer {
    info: DisplayInfo,
    params: CanvasParams,
    rotation: u16,
    size: (u32, u32),
    sensors: Vec<String>,
    layers: Vec<PreparedLayer>,
    /// Delay of each timeline step (one entry of `Duration::ZERO` when static).
    timeline: Vec<Duration>,
    /// For each timeline step, the frame index to sample from each `PreparedLayer`.
    frame_indices: Vec<Vec<usize>>,
    cache: CanvasCache,
    renders: usize,
}

impl CanvasRenderer {
    pub fn new(info: &DisplayInfo, params: CanvasParams, rotation: u16) -> Result<Self> {
        check_args(info, rotation)?;
        let size = upright_size(info, rotation);
        Self::build(info, params, rotation, size, false)
    }

    fn build(
        info: &DisplayInfo,
        params: CanvasParams,
        rotation: u16,
        size: (u32, u32),
        still_only: bool,
    ) -> Result<Self> {
        let interval =
            Duration::from_secs_f64(1.0 / f64::from(info.max_fps.clamp(1, MAX_CANVAS_FPS)));
        let mut sensors = Vec::new();
        let mut layers = Vec::new();

        for layer in &params.layers {
            if !layer.visible || layer.opacity <= 0.0 || layer.w < 1.0 || layer.h < 1.0 {
                continue;
            }
            let lw = (layer.w.round() as u32).clamp(1, 4096);
            let lh = (layer.h.round() as u32).clamp(1, 4096);
            let kind = match &layer.kind {
                CanvasLayerKind::Image { path, fit } => {
                    let trimmed = path.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let frames =
                        load_image_layer(Path::new(trimmed), (lw, lh), *fit, interval, still_only)?;
                    PreparedKind::Image(frames)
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
                } => {
                    let key = sensor.trim();
                    let slot = if key.is_empty() {
                        None
                    } else {
                        sensors.push(key.to_owned());
                        Some(sensors.len() - 1)
                    };
                    PreparedKind::Sensor {
                        slot,
                        format: format.clone(),
                        unit: unit.clone(),
                        font_size: *font_size,
                        color: *color,
                        align: *align,
                    }
                }
            };
            layers.push(PreparedLayer {
                kind,
                x: layer.x,
                y: layer.y,
                w: layer.w,
                h: layer.h,
                rotation: layer.rotation,
                opacity: layer.opacity.clamp(0.0, 1.0),
            });
        }

        let (timeline, frame_indices) = build_timeline(&layers, interval);

        Ok(Self {
            info: info.clone(),
            params,
            rotation,
            size,
            sensors,
            layers,
            timeline,
            frame_indices,
            cache: CanvasCache::new(GAUGE_CACHE_CAP),
            renders: 0,
        })
    }

    pub fn sensors(&self) -> &[String] {
        &self.sensors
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
        let frame = Arc::new(self.render_uncached(key, idx)?);
        self.renders += 1;
        self.cache.put((key.clone(), idx), Arc::clone(&frame));
        Ok(frame)
    }

    pub fn renders(&self) -> usize {
        self.renders
    }

    fn render_pixmap(&self, key: &CanvasKey, idx: usize) -> Result<Pixmap> {
        let idx = idx % self.timeline.len();
        let mut pm = Pixmap::new(self.size.0, self.size.1)
            .ok_or_else(|| RenderError::Invalid("display has no size".into()))?;
        pm.fill(color(self.params.background_color, 255));

        let indices = &self.frame_indices[idx];
        for (layer_idx, layer) in self.layers.iter().enumerate() {
            let frame_idx = indices[layer_idx];
            draw_layer(&mut pm, layer, key, frame_idx);
        }
        Ok(pm)
    }

    fn render_uncached(&self, key: &CanvasKey, idx: usize) -> Result<EncodedImage> {
        let pm = self.render_pixmap(key, idx)?;
        finish_frame(&self.info, self.rotation, &pm)
    }
}

/// One-shot render without cache (also used by tests).
pub fn render_canvas(
    info: &DisplayInfo,
    params: &CanvasParams,
    rotation: u16,
    readings: &[Option<(f32, SensorUnit)>],
) -> Result<EncodedImage> {
    let slots = readings
        .iter()
        .map(|r| GaugeKey::from_reading(*r))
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
) -> Result<Vec<u8>> {
    check_args(info, rotation)?;
    let size = upright_size(info, rotation);
    let renderer = CanvasRenderer::build(info, params.clone(), rotation, size, true)?;
    let pm = renderer.render_pixmap(key, 0)?;
    upright_jpeg(&pm, max_edge)
}

fn draw_layer(pm: &mut Pixmap, layer: &PreparedLayer, key: &CanvasKey, frame_idx: usize) {
    let paint = PixmapPaint {
        opacity: layer.opacity,
        ..PixmapPaint::default()
    };
    let transform = if layer.rotation.abs() > f32::EPSILON {
        let cx = layer.x + layer.w / 2.0;
        let cy = layer.y + layer.h / 2.0;
        Transform::from_translate(layer.x, layer.y).post_rotate_at(layer.rotation, cx, cy)
    } else {
        Transform::from_translate(layer.x, layer.y)
    };

    match &layer.kind {
        PreparedKind::Image(img) => {
            let (src, _) = &img.frames[frame_idx % img.frames.len()];
            pm.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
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
    let val = match key.bucket {
        Some(v) => v.to_string(),
        None => "--".to_owned(),
    };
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

fn build_timeline(
    layers: &[PreparedLayer],
    interval: Duration,
) -> (Vec<Duration>, Vec<Vec<usize>>) {
    let animated: Vec<(usize, &ImageLayerFrames)> = layers
        .iter()
        .enumerate()
        .filter_map(|(i, l)| match &l.kind {
            PreparedKind::Image(img) if img.frames.len() > 1 => Some((i, img)),
            _ => None,
        })
        .collect();

    if animated.is_empty() {
        return (vec![Duration::ZERO], vec![vec![0; layers.len()]]);
    }

    if animated.len() == 1 {
        let (anim_idx, img) = animated[0];
        let n = img.frames.len();
        let mut delays = Vec::with_capacity(n);
        let mut indices = Vec::with_capacity(n);
        for f in 0..n {
            let start = img.frames[f].1;
            let end = img.frames.get(f + 1).map_or(img.total_duration, |x| x.1);
            delays.push(end.saturating_sub(start).max(interval));
            let mut row = vec![0; layers.len()];
            row[anim_idx] = f;
            indices.push(row);
        }
        return (delays, indices);
    }

    // Multiple animated GIFs: sample on a shared timeline at `interval`.
    let max_dur = animated
        .iter()
        .map(|(_, img)| img.total_duration.as_secs_f64())
        .fold(0.0f64, f64::max)
        .min(MAX_TIMELINE_SECS);
    let step_secs = interval.as_secs_f64().max(0.02);
    let count = ((max_dur / step_secs).round() as usize).clamp(1, MAX_TIMELINE_FRAMES);
    let step = Duration::from_secs_f64(step_secs);

    let mut delays = Vec::with_capacity(count);
    let mut indices = Vec::with_capacity(count);
    for t_idx in 0..count {
        let t_ms = (step * t_idx as u32).as_millis();
        let mut row = vec![0; layers.len()];
        for &(layer_idx, img) in &animated {
            let total_ms = img.total_duration.as_millis().max(1);
            let local_ms = t_ms % total_ms;
            let frame_idx = img
                .frames
                .partition_point(|(_, start)| start.as_millis() <= local_ms)
                .saturating_sub(1);
            row[layer_idx] = frame_idx;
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
        }
    }

    fn pixel_at(img: &EncodedImage, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * img.width as usize + x as usize) * 3;
        [img.data[i], img.data[i + 1], img.data[i + 2]]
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
                },
            ],
        )
        .unwrap();

        let img = render_canvas(&info, &params, 0, &[]).unwrap();
        // Background outside both
        assert_eq!(pixel_at(&img, 0, 0), [0, 0, 0]);
        // Only red layer
        assert_eq!(pixel_at(&img, 7, 7), [255, 0, 0]);
        // Overlap: blue on top of red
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
        // Second fetch hits cache
        let _ = renderer.frame_at(&key, 0).unwrap();
        assert_eq!(renderer.renders(), 2);

        let key = GaugeKey::from_reading(Some((67.0, SensorUnit::Celsius)));
        let formatted = format_sensor_text(key, None, None);
        assert_eq!(formatted, "67℃");
        assert!(!formatted.contains("°C"));
    }
}
