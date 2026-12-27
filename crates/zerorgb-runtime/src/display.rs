//! Display playback engine: one helper thread per device that owns screens.
//!
//! Decoding, resizing and encoding (the heavy part of `zerorgb-display`) happen here and never
//! on the device worker thread. The engine publishes ready frames into one [`FrameSlot`] per
//! display ("latest frame wins") and pokes the worker, which hands them to the driver. A slow
//! device therefore drops animation frames instead of queueing them.
//!
//! Playback rules:
//! * a still image / solid color is rendered once and published once; when the display declares
//!   `keepalive_ms` it is re-published at that interval;
//! * an animated GIF is decoded once, every frame is cached (encoded), and the frames loop with
//!   their own delays (already capped to the display's `max_fps` by `zerorgb-display`);
//! * a new spec for a display cancels a running decode of the old one;
//! * a gauge or panel is a live source: about once per second (or every `keepalive_ms` when that is
//!   shorter) the engine reads the sensor, quantizes it to an integer and publishes a frame only
//!   when that integer changed (or the keepalive is due). Frames come from a [`GaugeRenderer`]
//!   LRU shared by every screen of the device with identical gauge settings.

use crate::h264::{transcode_or_load, H264Clip, H264TranscodeSettings};
use crate::html_sidecar::{html_sidecar, LoadedWidget, SidecarError, SidecarLease};
use crate::sensors::SensorHub;
use crate::worker::WorkerCmd;
use chrono::{Datelike, Timelike};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use zerorgb_api::{AlertLevel, Event};
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::{DisplayInfo, DisplayMode, EncodedImage};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;
use zerorgb_display::{
    design_from_mode, render_canvas_background_still, BackgroundKind, CanvasKey, CanvasParams,
    CanvasRenderer, GaugeKey, MediaFrame, RenderError,
};
use zerorgb_html::{
    analyze_css_animations, compute_data_key, load_example_widget, load_widget, AnimationPlan,
    NowCtx, ScreenCtx, SensorInput, TemplateContext, WidgetPackage, MAX_HTML_FPS,
};

/// Sensor readings older than this count as missing.
const SENSOR_MAX_AGE: Duration = Duration::from_secs(5);
/// How often a gauge looks at the sensor hub.
const GAUGE_POLL: Duration = Duration::from_secs(1);
/// Frame rate of CSS animations in widgets that do not ask for one.
const DEFAULT_WIDGET_FPS: u32 = 15;
/// Duration of smooth ease-out transitions when a live sensor value changes.
pub const VALUE_TRANSITION_DURATION: Duration = Duration::from_millis(500);
/// Upper bound for the frame rate of value transitions (devices cap it further with `max_fps`).
const TWEEN_MAX_FPS: u32 = 30;

/// Delay until the next frame: value transitions run at the device's frame rate (at most
/// [`TWEEN_MAX_FPS`]) so they look smooth, CSS animations at the widget's own frame rate.
fn frame_step(idle: Duration, css_fps: Option<u32>, tween_device_fps: Option<u32>) -> Duration {
    let per = |fps: u32| Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
    let mut step = idle;
    if let Some(fps) = css_fps {
        step = step.min(per(fps));
    }
    if let Some(fps) = tween_device_fps {
        step = step.min(per(fps.clamp(1, TWEEN_MAX_FPS)));
    }
    step
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Smoothly interpolates one sensor slot toward its latest target reading.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SlotTween {
    current: f32,
    from: f32,
    to: f32,
    started_at: Option<Instant>,
    unit: SensorUnit,
}

impl SlotTween {
    fn sample(
        slot: &mut Option<Self>,
        reading: Option<(f32, SensorUnit)>,
        now: Instant,
    ) -> (Option<(f32, SensorUnit)>, bool) {
        let Some((target, unit)) = reading.filter(|(v, _)| v.is_finite()) else {
            *slot = None;
            return (None, false);
        };
        let Some(tw) = slot.as_mut() else {
            *slot = Some(Self {
                current: target,
                from: target,
                to: target,
                started_at: None,
                unit,
            });
            return (Some((target, unit)), false);
        };

        let same_bucket = GaugeKey::from_reading(Some((target, unit)))
            == GaugeKey::from_reading(Some((tw.to, tw.unit)));
        tw.unit = unit;
        if tw.started_at.is_none() && same_bucket {
            // Sub-integer jitter that rounds to the same displayed value needs no transition.
            tw.current = target;
            tw.to = target;
            return (Some((tw.current, tw.unit)), false);
        }
        if (target - tw.to).abs() > f32::EPSILON {
            tw.from = tw.current;
            tw.to = target;
            tw.started_at = Some(now);
        }

        let Some(start) = tw.started_at else {
            return (Some((tw.current, tw.unit)), false);
        };
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= VALUE_TRANSITION_DURATION {
            tw.current = tw.to;
            tw.started_at = None;
            (Some((tw.current, tw.unit)), false)
        } else {
            let t = elapsed.as_secs_f32() / VALUE_TRANSITION_DURATION.as_secs_f32();
            tw.current = tw.from + (tw.to - tw.from) * ease_out_cubic(t);
            (Some((tw.current, tw.unit)), true)
        }
    }
}

/// What a screen should show: the user's mode, rotation, and whether hardware layers are enabled.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spec {
    pub mode: DisplayMode,
    pub rotation: u16,
    pub hardware_layers: bool,
}

/// Mailbox between the engine (producer) and the device worker (consumer) for single-layer frames.
#[derive(Default)]
pub(crate) struct FrameSlot {
    frame: Mutex<Option<Arc<EncodedImage>>>,
}

impl FrameSlot {
    pub fn take(&self) -> Option<Arc<EncodedImage>> {
        self.frame.lock().take()
    }
}

/// Background layer produced by the engine for hardware two-layer displays.
#[derive(Debug, Clone)]
pub(crate) enum BackgroundOutput {
    Static(Arc<EncodedImage>),
    H264(H264Clip),
}

/// Mailbox between the engine (producer) and the device worker (consumer) for two-layer frames.
#[derive(Default)]
pub(crate) struct LayerSlot {
    background: Mutex<Option<BackgroundOutput>>,
    overlay: Mutex<Option<Arc<Vec<u8>>>>,
}

impl LayerSlot {
    pub fn take_background(&self) -> Option<BackgroundOutput> {
        self.background.lock().take()
    }

    pub fn take_overlay(&self) -> Option<Arc<Vec<u8>>> {
        self.overlay.lock().take()
    }

    pub fn clear(&self) {
        *self.background.lock() = None;
        *self.overlay.lock() = None;
    }
}

enum EngineCmd {
    /// `None` stops managing the screen (it keeps showing the last frame).
    Set {
        display: String,
        spec: Option<Spec>,
    },
    /// Worker hit an error in two-layer mode; switch this screen to full-frame JPEG.
    FallbackSingleLayer {
        display: String,
    },
    Stop,
}

pub(crate) struct DisplayPaths {
    pub h264_cache: PathBuf,
    pub widgets: Option<PathBuf>,
    pub dump_frames: Option<PathBuf>,
}

pub(crate) struct DisplayEngine {
    tx: Sender<EngineCmd>,
    slots: HashMap<String, Arc<FrameSlot>>,
    layer_slots: HashMap<String, Arc<LayerSlot>>,
    join: Option<JoinHandle<()>>,
}

impl DisplayEngine {
    /// Start the helper thread. `notify` is the worker's own command channel; the engine sends
    /// `WorkerCmd::DisplayReady` after filling a slot.
    pub fn spawn(
        device: DeviceId,
        displays: &[DisplayInfo],
        notify: Sender<WorkerCmd>,
        events: broadcast::Sender<Event>,
        sensors: Arc<SensorHub>,
        paths: DisplayPaths,
    ) -> Option<Self> {
        let slots: HashMap<String, Arc<FrameSlot>> = displays
            .iter()
            .map(|d| (d.id.clone(), Arc::new(FrameSlot::default())))
            .collect();
        let layer_slots: HashMap<String, Arc<LayerSlot>> = displays
            .iter()
            .map(|d| (d.id.clone(), Arc::new(LayerSlot::default())))
            .collect();
        let (tx, rx) = crossbeam_channel::unbounded();
        let thread_slots = slots.clone();
        let thread_layer_slots = layer_slots.clone();
        let infos = displays.to_vec();
        let dump_dir = dump_dir_for(paths.dump_frames.as_deref());
        let join = std::thread::Builder::new()
            .name(format!("zerorgb-disp-{device}"))
            .spawn(move || {
                Runner {
                    device,
                    infos,
                    slots: thread_slots,
                    layer_slots: thread_layer_slots,
                    notify,
                    events,
                    sensors,
                    h264_cache_dir: paths.h264_cache,
                    widgets_dir: paths.widgets,
                    dump_dir,
                    plays: HashMap::new(),
                    gauges: HashMap::new(),
                    html_frames: HashMap::new(),
                    html_epoch: Instant::now(),
                }
                .run(&rx);
            })
            .map_err(|e| tracing::error!("cannot spawn display thread: {e}"))
            .ok()?;
        Some(Self {
            tx,
            slots,
            layer_slots,
            join: Some(join),
        })
    }

    pub fn set(&self, display: &str, spec: Option<Spec>) {
        let _ = self.tx.send(EngineCmd::Set {
            display: display.to_owned(),
            spec,
        });
    }

    pub fn fallback_single_layer(&self, display: &str) {
        let _ = self.tx.send(EngineCmd::FallbackSingleLayer {
            display: display.to_owned(),
        });
    }

    pub fn slots(&self) -> impl Iterator<Item = (&String, &Arc<FrameSlot>)> {
        self.slots.iter()
    }

    pub fn layer_slot(&self, display: &str) -> Option<&Arc<LayerSlot>> {
        self.layer_slots.get(display)
    }
}

impl Drop for DisplayEngine {
    fn drop(&mut self) {
        let _ = self.tx.send(EngineCmd::Stop);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Playback state of one display.
struct Play {
    spec: Spec,
    frames: Vec<MediaFrame>,
    /// Index of the frame to publish next.
    next_idx: usize,
    /// When to publish the next frame (animation step or keepalive); `None` = idle.
    due: Option<Instant>,
    keepalive: Option<Duration>,
    /// Set for designs: they poll the sensors instead of walking `frames`.
    live: Option<Live>,
}

struct CanvasHtmlLayer {
    layer_idx: usize,
    pkg: WidgetPackage,
    loaded: Option<LoadedWidget>,
    next_load_retry: Instant,
    params: serde_json::Map<String, serde_json::Value>,
    screen: ScreenCtx,
    animations_enabled: bool,
    animation_plan: AnimationPlan,
    /// Frame rate of its CSS animations: the widget's own, capped at the device's.
    fps: u32,
    /// Same widget, size and settings = same picture: screens with an equal layer share renders.
    fingerprint: u64,
    /// Data key and frame period of the last frame drawn for this layer.
    drawn: Option<(u64, u64)>,
    /// Last successfully rendered frame, kept across sidecar restarts/backoff.
    last_good: Option<(u64, Arc<zerorgb_html::RgbaImage>)>,
    _lease: SidecarLease,
}

impl Drop for CanvasHtmlLayer {
    fn drop(&mut self) {
        if let Some(lw) = self.loaded.take() {
            html_sidecar().unload_widget(lw.handle, lw.generation);
        }
    }
}

impl CanvasHtmlLayer {
    fn ensure_loaded(&mut self, now: Instant) -> Option<&LoadedWidget> {
        if self.loaded.is_none() && now >= self.next_load_retry {
            match html_sidecar().load_widget(
                &self.pkg,
                self.screen.width,
                self.screen.height,
                self.screen.round,
                self.fps,
            ) {
                Ok(lw) => {
                    self.animation_plan = lw.animation_plan;
                    self.loaded = Some(lw);
                }
                Err(SidecarError::Backoff) => {
                    self.next_load_retry = now + Duration::from_millis(250);
                }
                Err(_) => {
                    self.next_load_retry = now + Duration::from_secs(2);
                }
            }
        }
        self.loaded.as_ref()
    }

    fn render_frame(
        &mut self,
        ctx: &TemplateContext,
        step: u64,
        now: Instant,
    ) -> Result<zerorgb_html::RgbaImage, SidecarError> {
        let (handle, generation) = {
            let lw = self.ensure_loaded(now).ok_or(SidecarError::Missing)?;
            (lw.handle, lw.generation)
        };
        match html_sidecar().render(
            handle,
            generation,
            ctx,
            step,
            self.screen.width,
            self.screen.height,
        ) {
            Ok(img) => Ok(img),
            Err(SidecarError::StaleGeneration) => {
                self.loaded = None;
                self.next_load_retry = now;
                let lw = self.ensure_loaded(now).ok_or(SidecarError::Backoff)?;
                html_sidecar().render(
                    lw.handle,
                    lw.generation,
                    ctx,
                    step,
                    self.screen.width,
                    self.screen.height,
                )
            }
            Err(e) => Err(e),
        }
    }
}

/// Live design state of one display.
struct Live {
    /// Sensor keys, one per design slot.
    sensors: Vec<String>,
    /// Decimal precision (`0..=2`) per sensor slot.
    decimals: Vec<u8>,
    /// Per-slot value transition state.
    tweens: Vec<Option<SlotTween>>,
    /// Effective max FPS used to pace intermediate transition frames (for overlays, capped at
    /// the device's `overlay_max_fps`).
    max_fps: u32,
    /// True when rendering transparent PNG overlays onto the hardware overlay layer.
    overlay_only: bool,
    /// Key into `Runner::gauges`.
    renderer: String,
    /// What was published last, and when.
    last: Option<(LiveKey, Instant)>,
    /// The last render failed (alert once per streak).
    failing: bool,
    /// HTML layers inside a Canvas mode, if any.
    canvas_html: Vec<CanvasHtmlLayer>,
    /// Tween state for canvas HTML layers.
    canvas_html_tweens: HashMap<String, Option<SlotTween>>,
}

/// Everything the picture of a live screen depends on besides its animated background.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveKey {
    /// Clock minute of the day and local date (`yyyymmdd`).
    minute: Option<(u16, u32)>,
    /// Second within the minute (only for `ClockFormat::HhMmSs`).
    second: Option<u8>,
    slots: Vec<GaugeKey>,
}

/// A design renderer (owns a frame cache).
struct Renderer(CanvasRenderer);

impl Renderer {
    fn needs_minute(&self) -> bool {
        self.0.needs_minute() || self.0.needs_date()
    }

    fn needs_second(&self) -> bool {
        self.0.needs_second()
    }

    fn frame_count(&self) -> usize {
        self.0.frame_count()
    }

    fn frame_delay(&self, idx: usize) -> Duration {
        self.0.frame_delay(idx)
    }

    fn canvas_key(&self, key: &LiveKey) -> CanvasKey {
        let r = &self.0;
        let minute = r.needs_minute().then(|| key.minute.map_or(0, |m| m.0));
        let date = r.needs_date().then(|| key.minute.map_or(0, |m| m.1));
        let second = r.needs_second().then(|| key.second.unwrap_or(0));
        CanvasKey::new(key.slots.clone()).with_clock(minute, second, date)
    }

    fn frame_at(&mut self, key: &LiveKey, idx: usize) -> Result<Arc<EncodedImage>, RenderError> {
        let ck = self.canvas_key(key);
        self.0.frame_at(&ck, idx)
    }

    fn overlay_png_at(&mut self, key: &LiveKey, idx: usize) -> Result<Arc<Vec<u8>>, RenderError> {
        let ck = self.canvas_key(key);
        self.0.overlay_png_at(&ck, idx)
    }
}

/// Local time of day in minutes, local date as `yyyymmdd`, and second within the minute.
fn local_clock() -> (u16, u32, u8) {
    let now = chrono::Local::now();
    (
        (now.hour() * 60 + now.minute()) as u16,
        now.year() as u32 * 10_000 + now.month() * 100 + now.day(),
        now.second() as u8,
    )
}

struct Runner {
    device: DeviceId,
    infos: Vec<DisplayInfo>,
    slots: HashMap<String, Arc<FrameSlot>>,
    layer_slots: HashMap<String, Arc<LayerSlot>>,
    notify: Sender<WorkerCmd>,
    events: broadcast::Sender<Event>,
    sensors: Arc<SensorHub>,
    h264_cache_dir: PathBuf,
    widgets_dir: Option<PathBuf>,
    dump_dir: Option<PathBuf>,
    plays: HashMap<String, Play>,
    /// Gauge renderers (with their frame caches) by configuration, shared between displays.
    gauges: HashMap<String, Renderer>,
    /// Rendered HTML widget bitmaps by (layer fingerprint, data and animation step), so every
    /// screen showing the same widget on the same data takes one render between them.
    html_frames: HashMap<(u64, u64), Arc<zerorgb_html::RgbaImage>>,
    /// Zero of the animation clock, shared so equal widgets on different screens stay in step.
    html_epoch: Instant,
}

impl Runner {
    fn run(mut self, rx: &Receiver<EngineCmd>) {
        // display -> latest requested spec, waiting to be rendered.
        let mut pending: HashMap<String, Option<Spec>> = HashMap::new();
        loop {
            let next_due = self.plays.values().filter_map(|p| p.due).min();
            let first = if pending.is_empty() {
                match next_due {
                    Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                        Ok(c) => Some(c),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    },
                    None => match rx.recv() {
                        Ok(c) => Some(c),
                        Err(_) => return,
                    },
                }
            } else {
                None
            };
            for cmd in first.into_iter().chain(rx.try_iter()) {
                match cmd {
                    EngineCmd::Stop => return,
                    EngineCmd::Set { display, spec } => {
                        pending.insert(display, spec);
                    }
                    EngineCmd::FallbackSingleLayer { display } => {
                        if let Some(play) = self.plays.get(&display) {
                            if play.spec.hardware_layers {
                                let mut fallback = play.spec.clone();
                                fallback.hardware_layers = false;
                                pending.insert(display, Some(fallback));
                            }
                        }
                    }
                }
            }
            if let Some(display) = pending.keys().next().cloned() {
                let spec = pending.remove(&display).flatten();
                if let Err(RenderError::Cancelled) = self.apply(&display, spec.clone(), rx) {
                    // A newer command arrived while decoding; it wins for the same display.
                    pending.entry(display).or_insert(spec);
                }
            }
            self.tick(Instant::now());
        }
    }

    fn alert(&self, screen: &str, key: &str, message: impl Into<String>, error: Option<&str>) {
        let message = message.into();
        tracing::warn!("{}: display {screen}: {message}", self.device);
        let device = self.device.to_string();
        let mut ev = Event::alert_with_key(
            AlertLevel::Warning,
            key,
            format!("{device} display {screen}: {message}"),
        )
        .with_params([("device", device.as_str()), ("display", screen)]);
        if let Some(error) = error {
            ev = ev.with_param("error", error);
        }
        let _ = self.events.send(ev);
    }

    fn alert_render_failed(&self, screen: &str, error: &impl std::fmt::Display) {
        let err_s = error.to_string();
        self.alert(
            screen,
            "alerts.display.renderFailed",
            &err_s,
            Some(err_s.as_str()),
        );
    }

    fn publish(&self, display: &str, frame: &Arc<EncodedImage>) {
        dump_frame_in(
            self.dump_dir.as_deref(),
            &self.device.to_string(),
            display,
            frame,
        );
        if let Some(slot) = self.slots.get(display) {
            *slot.frame.lock() = Some(Arc::clone(frame));
            let _ = self.notify.send(WorkerCmd::DisplayReady);
        }
    }

    fn publish_background(&self, display: &str, bg: BackgroundOutput) {
        if let Some(slot) = self.layer_slots.get(display) {
            *slot.background.lock() = Some(bg);
            let _ = self.notify.send(WorkerCmd::DisplayReady);
        }
    }

    fn publish_overlay(&self, display: &str, png: &Arc<Vec<u8>>) {
        if let Some(slot) = self.layer_slots.get(display) {
            *slot.overlay.lock() = Some(Arc::clone(png));
            let _ = self.notify.send(WorkerCmd::DisplayReady);
        }
    }

    /// Publish every frame that is due and schedule the next one.
    fn tick(&mut self, now: Instant) {
        let due: Vec<String> = self
            .plays
            .iter()
            .filter(|(_, p)| p.due.is_some_and(|t| t <= now))
            .map(|(d, _)| d.clone())
            .collect();
        for display in due {
            if self.plays.get(&display).is_some_and(|p| p.live.is_some()) {
                self.tick_gauge(&display, now);
                continue;
            }
            let Some(play) = self.plays.get_mut(&display) else {
                continue;
            };
            let idx = play.next_idx % play.frames.len();
            let frame = Arc::clone(&play.frames[idx].image);
            let delay = play.frames[idx].delay;
            let animated = play.frames.len() > 1;
            play.next_idx = (idx + 1) % play.frames.len();
            let step = if animated {
                Some(delay)
            } else {
                play.keepalive
            };
            play.due = step.map(|s| now + s);
            self.publish(&display, &frame);
        }
    }

    /// Poll the sensors of a live gauge / panel. A still background publishes a frame only when
    /// the shown integers (or the panel's clock minute) changed or the keepalive is due; an
    /// animated background publishes every frame at the GIF's pace.
    fn tick_gauge(&mut self, display: &str, now: Instant) {
        let Some(play) = self.plays.get_mut(display) else {
            return;
        };
        let Some(live) = play.live.as_mut() else {
            return;
        };
        let Some(renderer) = self.gauges.get_mut(&live.renderer) else {
            return;
        };
        let snapshot = self.sensors.snapshot();
        let mut any_animating = false;
        // Fastest CSS animation among the widgets that are drawing one.
        let mut css_fps: Option<u32> = None;
        // An HTML layer got a new bitmap, so the picture changed whatever the sensors did.
        let mut html_changed = false;
        // Update any Canvas HTML layers
        {
            let canvas_r = &mut renderer.0;
            if !live.canvas_html.is_empty() {
                let (ctx, tween_anim) = build_html_context_from_snapshot(
                    &snapshot,
                    Some(&mut live.canvas_html_tweens),
                    ScreenCtx {
                        width: 100,
                        height: 100,
                        round: false,
                    },
                    serde_json::Map::new(),
                    now,
                );
                any_animating |= tween_anim;
                let t_ms = now.saturating_duration_since(self.html_epoch).as_millis() as u64;
                if self.html_frames.len() > 64 {
                    self.html_frames.clear();
                }
                for layer in &mut live.canvas_html {
                    let mut layer_ctx = ctx.clone();
                    layer_ctx.screen = layer.screen.clone();
                    layer_ctx.params = layer.params.clone();
                    let dk = if let Some(loaded) = layer.ensure_loaded(now) {
                        compute_data_key(&layer_ctx, &loaded.used_vars)
                    } else {
                        // Engine missing or restarting: keep last_good if any, otherwise placeholder.
                        if let Some((id, img)) = &layer.last_good {
                            html_changed |=
                                canvas_r.set_html_overlay_keyed(layer.layer_idx, *id, img);
                        }
                        continue;
                    };
                    let animated =
                        layer.animations_enabled && layer.animation_plan != AnimationPlan::Static;
                    if animated {
                        css_fps = Some(css_fps.map_or(layer.fps, |f| f.max(layer.fps)));
                    }
                    // A widget redraws at most once per frame period of the shared clock, however
                    // fast the value moves; an animated one moves on every period.
                    let period = (1000 / u64::from(layer.fps.max(1))).max(1);
                    let frame_no = t_ms / period;
                    if !animated && layer.drawn.is_some_and(|(d, n)| d != dk && n == frame_no) {
                        // Too soon after the last frame: keep it and look again next tick.
                        any_animating = true;
                        continue;
                    }
                    let step = if animated { frame_no * period } else { 0 };
                    layer.drawn = Some((dk, frame_no));
                    let id = {
                        let mut hasher = DefaultHasher::new();
                        (dk, step, animated).hash(&mut hasher);
                        hasher.finish()
                    };
                    let slot = (layer.fingerprint, id);
                    let image = match self.html_frames.get(&slot) {
                        Some(img) => Some(Arc::clone(img)),
                        None => match layer.render_frame(&layer_ctx, step, now) {
                            Ok(rgba) => {
                                let img = Arc::new(rgba);
                                self.html_frames.insert(slot, Arc::clone(&img));
                                layer.last_good = Some((id, Arc::clone(&img)));
                                Some(img)
                            }
                            Err(_) => layer.last_good.as_ref().map(|(_, img)| Arc::clone(img)),
                        },
                    };
                    if let Some(img) = image {
                        let effective_id = layer
                            .last_good
                            .as_ref()
                            .filter(|(_, g)| Arc::ptr_eq(g, &img))
                            .map_or(id, |(gid, _)| *gid);
                        html_changed |=
                            canvas_r.set_html_overlay_keyed(layer.layer_idx, effective_id, &img);
                    }
                }
            }
        }
        let slots = live
            .sensors
            .iter()
            .enumerate()
            .zip(live.tweens.iter_mut())
            .map(|((i, s), tween)| {
                let reading = snapshot
                    .fresh(s, SENSOR_MAX_AGE, now)
                    .and_then(|v| snapshot.readings.get(s).map(|r| (v, r.unit)));
                let (interpolated, animating) = SlotTween::sample(tween, reading, now);
                any_animating |= animating;
                let dec = live.decimals.get(i).copied().unwrap_or(0);
                GaugeKey::from_reading_decimals(interpolated, dec)
            })
            .collect();
        let (min, date, sec) = local_clock();
        let key = LiveKey {
            minute: renderer.needs_minute().then_some((min, date)),
            second: renderer.needs_second().then_some(sec),
            slots,
        };
        let frames = renderer.frame_count();
        let idx = play.next_idx % frames;
        let keepalive_due = match (live.last.as_ref().map(|l| l.1), play.keepalive) {
            (Some(at), Some(k)) => now.saturating_duration_since(at) >= k,
            _ => false,
        };
        if frames > 1 {
            play.next_idx = (idx + 1) % frames;
            play.due = Some(now + renderer.frame_delay(idx));
        } else {
            let idle_step = play.keepalive.map_or(GAUGE_POLL, |k| k.min(GAUGE_POLL));
            let step = frame_step(idle_step, css_fps, any_animating.then_some(live.max_fps));
            play.due = Some(now + step);
            if !html_changed && live.last.as_ref().is_some_and(|(k, _)| *k == key) && !keepalive_due
            {
                return;
            }
        }
        let overlay_only = live.overlay_only;
        if overlay_only {
            let mut fallback = play.spec.clone();
            match renderer.overlay_png_at(&key, idx) {
                Ok(png) => {
                    live.last = Some((key, now));
                    live.failing = false;
                    self.publish_overlay(display, &png);
                }
                Err(e) => {
                    let err_s = e.to_string();
                    self.alert(
                        display,
                        "alerts.display.overlayFallback",
                        format!("overlay render failed ({err_s}), falling back to full-frame JPEG"),
                        Some(err_s.as_str()),
                    );
                    if let Some(slot) = self.layer_slots.get(display) {
                        slot.clear();
                    }
                    fallback.hardware_layers = false;
                    let dummy = crossbeam_channel::never();
                    let _ = self.apply(display, Some(fallback), &dummy);
                }
            }
            return;
        }
        match renderer.frame_at(&key, idx) {
            Ok(frame) => {
                live.last = Some((key, now));
                live.failing = false;
                self.publish(display, &frame);
            }
            Err(e) => {
                let first = !live.failing;
                live.failing = true;
                if first {
                    self.alert_render_failed(display, &e);
                }
            }
        }
    }

    fn apply(
        &mut self,
        display: &str,
        spec: Option<Spec>,
        rx: &Receiver<EngineCmd>,
    ) -> Result<(), RenderError> {
        let Some(spec) = spec else {
            self.plays.remove(display);
            self.plays.shrink_to_fit();
            if let Some(slot) = self.layer_slots.get(display) {
                slot.clear();
            }
            if let Some(slot) = self.slots.get(display) {
                *slot.frame.lock() = None;
            }
            self.drop_unused_gauges();
            self.prune_html_frames();
            return Ok(());
        };
        if self.plays.get(display).is_some_and(|p| p.spec == spec) {
            return Ok(());
        }
        let Some(info) = self.infos.iter().find(|d| d.id == display).cloned() else {
            return Ok(());
        };
        // Gauges and panels are presets of a design now (settings saved by older versions).
        let mut spec = spec;
        match design_from_mode(&info, spec.rotation, &spec.mode) {
            Ok(Some(design)) => spec.mode = design,
            Ok(None) => {}
            Err(e) => {
                self.alert_render_failed(display, &e);
                self.plays.remove(display);
                self.plays.shrink_to_fit();
                self.drop_unused_gauges();
                self.prune_html_frames();
                return Ok(());
            }
        }
        if let DisplayMode::Canvas {
            background_color,
            background,
            layers,
        } = &spec.mode
        {
            let rotation = spec.rotation;
            let params = match CanvasParams::new(*background_color, layers.clone()) {
                Ok(p) => p.with_background(background.as_deref()),
                Err(e) => {
                    self.alert_render_failed(display, &e);
                    self.plays.remove(display);
                    self.plays.shrink_to_fit();
                    self.drop_unused_gauges();
                    self.prune_html_frames();
                    return Ok(());
                }
            };
            let slots = params.sensors();
            let decimals = params.slot_decimals();

            if spec.hardware_layers {
                if let Some(cap) = info.layers.clone() {
                    match self.prepare_background_layer(
                        display,
                        &info,
                        &cap,
                        *background_color,
                        background.as_deref(),
                        rotation,
                        rx,
                    ) {
                        Ok(Some(bg_out)) => {
                            if let Some(slot) = self.slots.get(display) {
                                *slot.frame.lock() = None;
                            }
                            if let Some(slot) = self.layer_slots.get(display) {
                                slot.clear();
                            }
                            let overlay_cap = cap.overlay_max_fps.clamp(1, info.max_fps);
                            let overlay_bytes = cap.overlay_max_bytes;
                            if self.apply_live(
                                display,
                                &info,
                                spec.clone(),
                                slots.clone(),
                                decimals.clone(),
                                true,
                                overlay_cap,
                                || {
                                    CanvasRenderer::new_overlay(
                                        &info,
                                        params.clone(),
                                        rotation,
                                        overlay_bytes,
                                    )
                                    .map(Renderer)
                                },
                            ) {
                                self.publish_background(display, bg_out);
                            }
                            return Ok(());
                        }
                        Ok(None) => {
                            spec.hardware_layers = false;
                        }
                        Err(RenderError::Cancelled) => return Err(RenderError::Cancelled),
                        Err(e) => {
                            let err_s = e.to_string();
                            self.alert(
                                display,
                                "alerts.display.hardwareBackgroundFallback",
                                format!("hardware background failed ({err_s}), falling back to full-frame JPEG"),
                                Some(err_s.as_str()),
                            );
                            spec.hardware_layers = false;
                        }
                    }
                } else {
                    spec.hardware_layers = false;
                }
            }

            if let Some(slot) = self.layer_slots.get(display) {
                slot.clear();
            }
            self.apply_live(
                display,
                &info,
                spec.clone(),
                slots,
                decimals,
                false,
                info.max_fps.max(1),
                || CanvasRenderer::new(&info, params, rotation).map(Renderer),
            );
            return Ok(());
        }
        if let Some(slot) = self.layer_slots.get(display) {
            slot.clear();
        }
        let cancel = || !rx.is_empty();
        let mut animation_warning = None;
        let rendered = match &spec.mode {
            DisplayMode::Off => zerorgb_display::render_solid(&info, Rgb::BLACK).map(single),
            DisplayMode::Color { color } => {
                zerorgb_display::render_solid(&info, *color).map(single)
            }
            DisplayMode::Gauge { .. } | DisplayMode::Panel { .. } | DisplayMode::Canvas { .. } => {
                unreachable!("handled above")
            }
            DisplayMode::Media { path, fit } => zerorgb_display::render_media_with(
                &info,
                Path::new(path),
                *fit,
                spec.rotation,
                &Default::default(),
                &cancel,
            )
            .map(|m| {
                animation_warning = m.warning;
                m.frames
            }),
        };
        if let Some(w) = animation_warning {
            let device = self.device.to_string();
            let screen = display;
            let msg = &w.message;
            tracing::warn!("{device}: display {screen}: {msg}");
            let _ = self.events.send(
                Event::alert_with_key(
                    AlertLevel::Warning,
                    "alerts.display.animationTooLarge",
                    format!("{device} display {screen}: {msg}"),
                )
                .with_params([
                    ("device", device.as_str()),
                    ("display", screen),
                    ("limitMb", &w.limit_mb.to_string()),
                    ("maxFrames", &w.max_frames.to_string()),
                ]),
            );
        }
        match rendered {
            Ok(frames) => {
                let keepalive = info
                    .keepalive_ms
                    .map(|ms| Duration::from_millis(u64::from(ms)));
                self.plays.insert(
                    display.to_owned(),
                    Play {
                        spec,
                        frames,
                        next_idx: 0,
                        due: Some(Instant::now()),
                        keepalive,
                        live: None,
                    },
                );
                self.drop_unused_gauges();
                self.prune_html_frames();
                Ok(())
            }
            Err(RenderError::Cancelled) => Err(RenderError::Cancelled),
            Err(e) => {
                self.alert_render_failed(display, &e);
                Ok(())
            }
        }
    }
}

impl Runner {
    #[allow(clippy::too_many_arguments)]
    fn prepare_background_layer(
        &self,
        display: &str,
        info: &DisplayInfo,
        cap: &zerorgb_core::display::DisplayLayersCapability,
        background_color: Rgb,
        background: Option<&str>,
        rotation: u16,
        rx: &Receiver<EngineCmd>,
    ) -> Result<Option<BackgroundOutput>, RenderError> {
        let trimmed = background.map(str::trim).filter(|s| !s.is_empty());
        let Some(bg_str) = trimmed else {
            let img = render_canvas_background_still(info, background_color, None, rotation)?;
            return Ok(Some(BackgroundOutput::Static(Arc::new(img))));
        };
        let bg_path = Path::new(bg_str);
        match zerorgb_display::inspect_background_source(bg_path)? {
            BackgroundKind::Still => {
                let img = render_canvas_background_still(
                    info,
                    background_color,
                    Some(bg_path),
                    rotation,
                )?;
                Ok(Some(BackgroundOutput::Static(Arc::new(img))))
            }
            BackgroundKind::Animated => {
                if !cap.h264 {
                    return Ok(None);
                }
                let turn = (rotation % 360 + info.rotation_offset % 360) % 360;
                let settings =
                    H264TranscodeSettings::for_canvas(info.width, info.height, turn, info.max_fps);
                let cancel = || !rx.is_empty();
                match transcode_or_load(&self.h264_cache_dir, bg_path, &settings, &cancel) {
                    Ok(clip) => Ok(Some(BackgroundOutput::H264(clip))),
                    Err(e) if e == "cancelled" => Err(RenderError::Cancelled),
                    Err(e) => {
                        self.alert(
                            display,
                            "alerts.display.h264TranscodeFallback",
                            format!("H.264 background transcode failed ({e}), falling back to full-frame JPEG"),
                            Some(e.as_str()),
                        );
                        Ok(None)
                    }
                }
            }
        }
    }

    /// Start a live screen (a design) whose renderer is built by `build` unless a screen
    /// with identical settings already owns one.
    #[allow(clippy::too_many_arguments)]
    fn apply_live(
        &mut self,
        display: &str,
        info: &DisplayInfo,
        spec: Spec,
        sensors: Vec<String>,
        decimals: Vec<u8>,
        overlay_only: bool,
        live_max_fps: u32,
        build: impl FnOnce() -> Result<Renderer, RenderError>,
    ) -> bool {
        // A widget may have been edited since its bitmaps were drawn.
        self.html_frames.clear();
        // Screens with the same panel geometry and settings share one renderer + cache.
        let renderer = format!(
            "ov={} {}x{} {:?} {:?} off{} {:?} rot{}",
            overlay_only,
            info.width,
            info.height,
            info.format,
            info.max_bytes,
            info.rotation_offset,
            spec.mode,
            spec.rotation
        );
        if !self.gauges.contains_key(&renderer) {
            match build() {
                Ok(r) => {
                    self.gauges.insert(renderer.clone(), r);
                }
                Err(e) => {
                    self.alert_render_failed(display, &e);
                    self.plays.remove(display);
                    self.plays.shrink_to_fit();
                    self.drop_unused_gauges();
                    self.prune_html_frames();
                    return false;
                }
            }
        }
        let max_widget_fps = if overlay_only {
            info.max_fps.min(live_max_fps)
        } else {
            info.max_fps
        };
        let now = Instant::now();
        let canvas_html = match self.gauges.get(&renderer) {
            Some(Renderer(canvas_r)) => canvas_r
                .html_layers()
                .into_iter()
                .filter_map(|(layer_idx, theme, w, h)| {
                    let layer_params = match &canvas_r.params().layers.get(layer_idx)?.kind {
                        zerorgb_core::display::CanvasLayerKind::Html { params, .. } => {
                            params.clone()
                        }
                        _ => serde_json::Map::new(),
                    };
                    let pkg = load_widget_pkg_in(self.widgets_dir.as_deref(), &theme).ok()?;
                    let merged = pkg.manifest.merged_params(&layer_params);
                    let animations_enabled = merged
                        .get("__animations")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true);
                    let screen = ScreenCtx {
                        width: w,
                        height: h,
                        round: false,
                    };
                    let fps = pkg
                        .manifest
                        .fps
                        .unwrap_or(DEFAULT_WIDGET_FPS)
                        .min(max_widget_fps)
                        .clamp(1, MAX_HTML_FPS);
                    let params_json = serde_json::Value::Object(merged.clone()).to_string();
                    let animation_plan = analyze_css_animations(&[&pkg.css, &pkg.html]);
                    let lease = html_sidecar().acquire_lease();
                    let loaded = html_sidecar()
                        .load_widget(&pkg, screen.width, screen.height, screen.round, fps)
                        .ok();
                    let next_load_retry = if loaded.is_some() {
                        now
                    } else {
                        now + Duration::from_secs(2)
                    };
                    Some(CanvasHtmlLayer {
                        layer_idx,
                        pkg,
                        loaded,
                        next_load_retry,
                        params: merged,
                        screen,
                        animations_enabled,
                        animation_plan,
                        fps,
                        drawn: None,
                        last_good: None,
                        _lease: lease,
                        fingerprint: {
                            let mut hasher = DefaultHasher::new();
                            (&theme, w, h, params_json).hash(&mut hasher);
                            hasher.finish()
                        },
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        let keepalive = info
            .keepalive_ms
            .map(|ms| Duration::from_millis(u64::from(ms)));
        self.plays.insert(
            display.to_owned(),
            Play {
                spec,
                frames: Vec::new(),
                next_idx: 0,
                due: Some(Instant::now()),
                keepalive,
                live: Some(Live {
                    tweens: vec![None; sensors.len()],
                    max_fps: live_max_fps.max(1),
                    overlay_only,
                    sensors,
                    decimals,
                    renderer,
                    last: None,
                    failing: false,
                    canvas_html,
                    canvas_html_tweens: HashMap::new(),
                }),
            },
        );
        self.drop_unused_gauges();
        self.prune_html_frames();
        true
    }

    fn drop_unused_gauges(&mut self) {
        let used: std::collections::HashSet<&str> = self
            .plays
            .values()
            .filter_map(|p| p.live.as_ref().map(|l| l.renderer.as_str()))
            .collect();
        self.gauges.retain(|k, _| used.contains(k.as_str()));
        self.gauges.shrink_to_fit();
    }

    fn prune_html_frames(&mut self) {
        let active_fps: std::collections::HashSet<u64> = self
            .plays
            .values()
            .filter_map(|p| p.live.as_ref())
            .flat_map(|l| l.canvas_html.iter().map(|c| c.fingerprint))
            .collect();
        if active_fps.is_empty() {
            self.html_frames.clear();
            self.html_frames.shrink_to_fit();
        } else {
            self.html_frames
                .retain(|(fp, _), _| active_fps.contains(fp));
            self.html_frames.shrink_to_fit();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.plays.clear();
        self.plays.shrink_to_fit();
        self.gauges.clear();
        self.gauges.shrink_to_fit();
        self.html_frames.clear();
        self.html_frames.shrink_to_fit();
        for slot in self.slots.values() {
            *slot.frame.lock() = None;
        }
        for slot in self.layer_slots.values() {
            slot.clear();
        }
    }
}

fn single(image: EncodedImage) -> Vec<MediaFrame> {
    vec![MediaFrame {
        image: Arc::new(image),
        delay: Duration::ZERO,
    }]
}

/// Example reading for a sensor key that has no live value (so previews always show something):
/// `58 °C` for temperatures, `980 RPM` for fans, `120 W` for power, `42 %` otherwise.
fn sample_reading(sensor: &str) -> (f32, SensorUnit) {
    let k = sensor.to_ascii_lowercase();
    if k.contains("temp") {
        (58.0, SensorUnit::Celsius)
    } else if k.contains("rpm") || k.contains("fan") || k.contains("pump") {
        (980.0, SensorUnit::Rpm)
    } else if k.contains("power") {
        (120.0, SensorUnit::Watts)
    } else {
        (42.0, SensorUnit::Percent)
    }
}

/// Upright JPEG preview (longer edge at most `max_edge`) of a design (or a gauge / panel, which
/// are designs) with the current sensor readings, falling back to example values for sensors
/// without a fresh reading. `Ok(None)` for every other mode.
pub fn preview_live_jpeg(
    sensors: &SensorHub,
    info: &DisplayInfo,
    mode: &DisplayMode,
    rotation: u16,
    max_edge: u32,
) -> Result<Option<Vec<u8>>, RenderError> {
    preview_live_jpeg_in(
        sensors,
        info,
        mode,
        rotation,
        max_edge,
        default_widgets_dir().as_deref(),
    )
}

/// Like [`preview_live_jpeg`], loading installed widgets from `widgets_dir`.
pub fn preview_live_jpeg_in(
    sensors: &SensorHub,
    info: &DisplayInfo,
    mode: &DisplayMode,
    rotation: u16,
    max_edge: u32,
    widgets_dir: Option<&Path>,
) -> Result<Option<Vec<u8>>, RenderError> {
    preview_live_encoded(
        sensors,
        info,
        mode,
        rotation,
        widgets_dir,
        |params, key, overlays, bg| {
            zerorgb_display::preview_canvas_jpeg_with_bg(
                info, params, rotation, key, max_edge, overlays, bg,
            )
        },
    )
}

/// Upright PNG preview (native resolution, or downscaled with `Lanczos3` if `max_edge` is smaller)
/// of a design / gauge / panel. `Ok(None)` for every other mode.
pub fn preview_live_png(
    sensors: &SensorHub,
    info: &DisplayInfo,
    mode: &DisplayMode,
    rotation: u16,
    max_edge: Option<u32>,
) -> Result<Option<Vec<u8>>, RenderError> {
    preview_live_png_in(
        sensors,
        info,
        mode,
        rotation,
        max_edge,
        default_widgets_dir().as_deref(),
    )
}

/// Like [`preview_live_png`], loading installed widgets from `widgets_dir`.
pub fn preview_live_png_in(
    sensors: &SensorHub,
    info: &DisplayInfo,
    mode: &DisplayMode,
    rotation: u16,
    max_edge: Option<u32>,
    widgets_dir: Option<&Path>,
) -> Result<Option<Vec<u8>>, RenderError> {
    preview_live_encoded(
        sensors,
        info,
        mode,
        rotation,
        widgets_dir,
        |params, key, overlays, bg| {
            zerorgb_display::preview_canvas_png(info, params, rotation, key, max_edge, overlays, bg)
        },
    )
}

fn preview_live_encoded(
    sensors: &SensorHub,
    info: &DisplayInfo,
    mode: &DisplayMode,
    rotation: u16,
    widgets_dir: Option<&Path>,
    encode_fn: impl FnOnce(
        &CanvasParams,
        &CanvasKey,
        &[(usize, zerorgb_html::RgbaImage)],
        Option<image::RgbImage>,
    ) -> Result<Vec<u8>, RenderError>,
) -> Result<Option<Vec<u8>>, RenderError> {
    let snapshot = sensors.snapshot();
    let now = Instant::now();
    let read = |s: &str| -> (f32, SensorUnit) {
        snapshot
            .fresh(s, SENSOR_MAX_AGE, now)
            .and_then(|v| snapshot.readings.get(s).map(|r| (v, r.unit)))
            .unwrap_or_else(|| sample_reading(s))
    };
    // Gauges and panels preview as the design they migrate to.
    let migrated = design_from_mode(info, rotation, mode)?;
    match migrated.as_ref().unwrap_or(mode) {
        DisplayMode::Canvas {
            background_color,
            background,
            layers,
        } => {
            let params = CanvasParams::new(*background_color, layers.clone())?
                .with_background(background.as_deref());
            let decimals = params.slot_decimals();
            let slots = params
                .sensors()
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    GaugeKey::from_reading_decimals(
                        Some(read(s)),
                        decimals.get(i).copied().unwrap_or(0),
                    )
                })
                .collect();
            let (min, date, sec) = local_clock();
            let key = CanvasKey::new(slots).with_clock(
                params.needs_minute().then_some(min),
                params.needs_second().then_some(sec),
                params.needs_date().then_some(date),
            );
            let overlays = html_overlays_in(widgets_dir, layers, |screen, p| {
                build_html_context_from_snapshot(&snapshot, None, screen, p, now).0
            });
            let video_bg = params
                .background
                .as_deref()
                .filter(|p| zerorgb_display::is_video_path(p))
                .and_then(|p| crate::h264::decode_video_first_frame(p).ok());
            encode_fn(&params, &key, &overlays, video_bg).map(Some)
        }
        _ => Ok(None),
    }
}

/// Renders every visible HTML widget layer of a design once, at its own size, for previews.
/// `ctx` builds the template data (live or sample readings) for a widget screen and its params.
/// Widgets that fail to load or render (including when the HTML engine is not installed) are left
/// out so the canvas renderer draws the placeholder.
pub fn html_overlays(
    layers: &[zerorgb_core::display::CanvasLayer],
    ctx: impl Fn(ScreenCtx, serde_json::Map<String, serde_json::Value>) -> TemplateContext,
) -> Vec<(usize, zerorgb_html::RgbaImage)> {
    html_overlays_in(default_widgets_dir().as_deref(), layers, ctx)
}

/// Like [`html_overlays`], loading installed widgets from `widgets_dir`.
pub fn html_overlays_in(
    widgets_dir: Option<&Path>,
    layers: &[zerorgb_core::display::CanvasLayer],
    ctx: impl Fn(ScreenCtx, serde_json::Map<String, serde_json::Value>) -> TemplateContext,
) -> Vec<(usize, zerorgb_html::RgbaImage)> {
    let sidecar = html_sidecar();
    if !sidecar.is_available() {
        return Vec::new();
    }
    layers
        .iter()
        .enumerate()
        .filter(|(_, l)| l.visible)
        .filter_map(|(idx, l)| {
            let zerorgb_core::display::CanvasLayerKind::Html { widget, params, .. } = &l.kind
            else {
                return None;
            };
            let pkg = load_widget_pkg_in(widgets_dir, widget).ok()?;
            let merged = pkg.manifest.merged_params(params);
            let screen = ScreenCtx {
                width: (l.w.round() as u32).clamp(1, 4096),
                height: (l.h.round() as u32).clamp(1, 4096),
                round: false,
            };
            let data = ctx(screen, merged);
            sidecar
                .check(&pkg, &data, 0, 10)
                .ok()
                .and_then(|out| out.image.map(|img| (idx, img)))
        })
        .collect()
}

/// Debug aid: when `ZERORGB_DUMP_FRAMES` names a directory (or `configured` exists), the latest
/// frame handed to each display is written there as `<display>.jpg` (JPEG) or `<display>.raw`.
pub(crate) fn dump_dir_for(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ZERORGB_DUMP_FRAMES") {
        return Some(PathBuf::from(dir));
    }
    configured.filter(|p| p.is_dir()).map(Path::to_path_buf)
}

/// True when frame dumping / delivery statistics were requested (see [`dump_frame_in`]).
pub(crate) fn diagnostics_enabled_in(configured: Option<&Path>) -> bool {
    dump_dir_for(configured).is_some()
}

fn dump_frame_in(dir: Option<&Path>, device: &str, display: &str, frame: &EncodedImage) {
    let Some(dir) = dir else {
        return;
    };
    let name: String = format!("{}__{display}", device.split('/').next().unwrap_or(device))
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ext = if frame.format == zerorgb_core::display::ImageFormat::Jpeg {
        "jpg"
    } else {
        "raw"
    };
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(format!("{name}.{ext}")), &frame.data);
}

/// Where installed and user-made HTML widgets live (`%APPDATA%\zerorgb\widgets`).
pub fn default_widgets_dir() -> Option<PathBuf> {
    Some(zerorgb_core::AppPaths::default_for_user().widgets_dir)
}

/// An installed widget package from `widgets_dir`, or a built-in example with that id.
pub fn load_widget_pkg_in(widgets_dir: Option<&Path>, id: &str) -> Result<WidgetPackage, String> {
    if let Some(dir) = widgets_dir {
        let widget_dir = dir.join(id);
        if widget_dir.join("widget.html").is_file() {
            return load_widget(&widget_dir).map_err(|e| e.to_string());
        }
    }
    load_example_widget(id).ok_or_else(|| format!("html widget not found: {id}"))
}

/// An installed widget package, or a built-in example with that id.
pub fn load_widget_pkg(id: &str) -> Result<WidgetPackage, String> {
    load_widget_pkg_in(default_widgets_dir().as_deref(), id)
}

pub fn build_html_context(
    sensors: &SensorHub,
    screen: ScreenCtx,
    params: serde_json::Map<String, serde_json::Value>,
) -> TemplateContext {
    let snapshot = sensors.snapshot();
    let (ctx, _) =
        build_html_context_from_snapshot(&snapshot, None, screen, params, Instant::now());
    ctx
}

fn build_html_context_from_snapshot(
    snapshot: &zerorgb_core::sensor::SensorSnapshot,
    mut tweens: Option<&mut HashMap<String, Option<SlotTween>>>,
    screen: ScreenCtx,
    params: serde_json::Map<String, serde_json::Value>,
    now: Instant,
) -> (TemplateContext, bool) {
    let mut any_animating = false;
    let mut readings = Vec::with_capacity(snapshot.readings.len());
    for (key, r) in &snapshot.readings {
        if now.saturating_duration_since(r.at) > SENSOR_MAX_AGE {
            continue;
        }
        let (val, unit) = if let Some(ref mut map) = tweens {
            let slot = map.entry(key.clone()).or_insert(None);
            let (interp, anim) = SlotTween::sample(slot, Some((r.value, r.unit)), now);
            any_animating |= anim;
            interp.unwrap_or((r.value, r.unit))
        } else {
            (r.value, r.unit)
        };
        readings.push(SensorInput {
            key: key.clone(),
            value: val,
            unit,
            label: key.clone(),
        });
    }
    (
        TemplateContext::build(screen, NowCtx::from_local(), &readings, params),
        any_animating,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_are_paced_by_the_device_not_the_widget_fps() {
        let idle = Duration::from_secs(1);
        // A 3 fps widget still tweens at the device rate (15 fps device => ~67 ms steps).
        let s = frame_step(idle, Some(3), Some(15));
        assert_eq!(s, Duration::from_secs_f64(1.0 / 15.0));
        // Fast devices are capped at 30 fps; a 0.5 s transition then gives 15 frames.
        let s = frame_step(idle, None, Some(60));
        assert_eq!(s, Duration::from_secs_f64(1.0 / 30.0));
        assert!(VALUE_TRANSITION_DURATION.as_secs_f64() / s.as_secs_f64() >= 15.0 - 1e-9);
        // Nothing animating: idle poll.
        assert_eq!(frame_step(idle, None, None), idle);
    }

    #[test]
    fn ease_out_cubic_is_monotonic_and_bounded() {
        assert!((ease_out_cubic(0.0) - 0.0).abs() < 1e-6);
        assert!((ease_out_cubic(1.0) - 1.0).abs() < 1e-6);
        assert!((ease_out_cubic(-0.5) - 0.0).abs() < 1e-6);
        assert!((ease_out_cubic(1.5) - 1.0).abs() < 1e-6);
        let mid = ease_out_cubic(0.5);
        // Ease-out reaches > 0.5 at midpoint (1 - 0.5^3 = 0.875)
        assert!((mid - 0.875).abs() < 1e-6);
        assert!(ease_out_cubic(0.25) < mid && mid < ease_out_cubic(0.75));
    }

    #[test]
    fn slot_tween_interpolates_with_ease_out_and_settles() {
        let t0 = Instant::now();
        let mut slot = None;

        // First sample initializes immediately without animating.
        let (r0, anim0) = SlotTween::sample(&mut slot, Some((20.0, SensorUnit::Celsius)), t0);
        assert!(!anim0);
        assert_eq!(r0, Some((20.0, SensorUnit::Celsius)));

        // Target jumps to 60 at t1.
        let t1 = t0 + Duration::from_secs(1);
        let (r1, anim1) = SlotTween::sample(&mut slot, Some((60.0, SensorUnit::Celsius)), t1);
        assert!(anim1);
        assert_eq!(r1, Some((20.0, SensorUnit::Celsius)));

        // Halfway through VALUE_TRANSITION_DURATION (250ms): 20 + 40 * 0.875 = 55.0.
        let t_mid = t1 + VALUE_TRANSITION_DURATION / 2;
        let (r_mid, anim_mid) =
            SlotTween::sample(&mut slot, Some((60.0, SensorUnit::Celsius)), t_mid);
        assert!(anim_mid);
        let v_mid = r_mid.unwrap().0;
        assert!((v_mid - 55.0).abs() < 1e-3, "got {v_mid}");

        // After VALUE_TRANSITION_DURATION: settles at 60.0 and stops animating.
        let t_end = t1 + VALUE_TRANSITION_DURATION;
        let (r_end, anim_end) =
            SlotTween::sample(&mut slot, Some((60.0, SensorUnit::Celsius)), t_end);
        assert!(!anim_end);
        assert_eq!(r_end, Some((60.0, SensorUnit::Celsius)));
    }

    #[test]
    fn slot_tween_skips_animation_when_steady_or_subinteger_jitter() {
        let t0 = Instant::now();
        let mut slot = None;

        let (_, anim0) = SlotTween::sample(&mut slot, Some((42.0, SensorUnit::Percent)), t0);
        assert!(!anim0);

        // Steady value stays idle.
        let (r1, anim1) = SlotTween::sample(
            &mut slot,
            Some((42.0, SensorUnit::Percent)),
            t0 + Duration::from_secs(1),
        );
        assert!(!anim1);
        assert_eq!(
            GaugeKey::from_reading(r1),
            GaugeKey::from_reading(Some((42.0, SensorUnit::Percent)))
        );

        // Sub-integer jitter that still rounds to 42 stays idle.
        let (r2, anim2) = SlotTween::sample(
            &mut slot,
            Some((42.3, SensorUnit::Percent)),
            t0 + Duration::from_secs(2),
        );
        assert!(!anim2);
        assert_eq!(
            GaugeKey::from_reading(r2),
            GaugeKey::from_reading(Some((42.0, SensorUnit::Percent)))
        );
    }

    fn test_runner() -> (
        Runner,
        Sender<EngineCmd>,
        Receiver<EngineCmd>,
        Receiver<WorkerCmd>,
    ) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (notify, notify_rx) = crossbeam_channel::unbounded();
        let (events, _) = broadcast::channel(16);
        let sensors = Arc::new(SensorHub::start(vec![], Duration::from_secs(1)));
        let info = DisplayInfo {
            id: "lcd".into(),
            name: "LCD".into(),
            width: 48,
            height: 48,
            shape: Default::default(),
            format: zerorgb_core::display::ImageFormat::Jpeg,
            max_fps: 30,
            max_bytes: None,
            has_brightness: false,
            keepalive_ms: None,
            rotation_offset: 0,
            layers: None,
        };
        let mut slots = HashMap::new();
        slots.insert("lcd".into(), Arc::new(FrameSlot::default()));
        let mut layer_slots = HashMap::new();
        layer_slots.insert("lcd".into(), Arc::new(LayerSlot::default()));
        let runner = Runner {
            device: DeviceId::new("test", "1"),
            infos: vec![info],
            slots,
            layer_slots,
            notify,
            events,
            sensors,
            h264_cache_dir: std::env::temp_dir(),
            widgets_dir: None,
            dump_dir: None,
            plays: HashMap::new(),
            gauges: HashMap::new(),
            html_frames: HashMap::new(),
            html_epoch: Instant::now(),
        };
        (runner, tx, rx, notify_rx)
    }

    #[test]
    fn html_frames_and_gauges_are_cleared_on_off_and_none() {
        let (mut runner, _tx, rx, _notify_rx) = test_runner();
        for i in 0..32u64 {
            runner
                .html_frames
                .insert((1, i), Arc::new(zerorgb_html::RgbaImage::new(48, 48)));
        }
        assert_eq!(runner.html_frames.len(), 32);

        // Switching to DisplayMode::Off clears and shrinks html_frames.
        runner
            .apply(
                "lcd",
                Some(Spec {
                    mode: DisplayMode::Off,
                    rotation: 0,
                    hardware_layers: false,
                }),
                &rx,
            )
            .unwrap();
        assert!(runner.html_frames.is_empty());
        assert_eq!(runner.html_frames.capacity(), 0);

        // Populate again and switch to None.
        for i in 0..16u64 {
            runner
                .html_frames
                .insert((2, i), Arc::new(zerorgb_html::RgbaImage::new(48, 48)));
        }
        runner.apply("lcd", None, &rx).unwrap();
        assert!(runner.html_frames.is_empty());
        assert_eq!(runner.html_frames.capacity(), 0);
        assert!(runner.plays.is_empty());
        assert_eq!(runner.plays.capacity(), 0);
    }
}
