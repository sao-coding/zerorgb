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

use crate::sensors::SensorHub;
use crate::worker::WorkerCmd;
use chrono::{Datelike, Timelike};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use zerorgb_api::{AlertLevel, Event};
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::{DisplayInfo, DisplayMode, DisplayShape, EncodedImage};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::Rgb;
use zerorgb_display::{
    CanvasKey, CanvasParams, CanvasRenderer, GaugeKey, GaugeParams, GaugeRenderer, MediaFrame,
    PanelKey, PanelParams, PanelRenderer, RenderError,
};
use zerorgb_html::{
    load_example_theme, load_theme, preview_html_jpeg, AnimationPlan, HtmlRenderer, NowCtx,
    ScreenCtx, SensorInput, TemplateContext, ThemePackage, MAX_HTML_FPS,
};

/// Sensor readings older than this count as missing.
const SENSOR_MAX_AGE: Duration = Duration::from_secs(5);
/// How often a gauge looks at the sensor hub.
const GAUGE_POLL: Duration = Duration::from_secs(1);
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

/// What a screen should show: the user's mode plus rotation (brightness is handled by the worker).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spec {
    pub mode: DisplayMode,
    pub rotation: u16,
}

/// Mailbox between the engine (producer) and the device worker (consumer).
#[derive(Default)]
pub(crate) struct FrameSlot {
    frame: Mutex<Option<Arc<EncodedImage>>>,
}

impl FrameSlot {
    pub fn take(&self) -> Option<Arc<EncodedImage>> {
        self.frame.lock().take()
    }
}

enum EngineCmd {
    /// `None` stops managing the screen (it keeps showing the last frame).
    Set {
        display: String,
        spec: Option<Spec>,
    },
    Stop,
}

pub(crate) struct DisplayEngine {
    tx: Sender<EngineCmd>,
    slots: HashMap<String, Arc<FrameSlot>>,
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
    ) -> Option<Self> {
        let slots: HashMap<String, Arc<FrameSlot>> = displays
            .iter()
            .map(|d| (d.id.clone(), Arc::new(FrameSlot::default())))
            .collect();
        let (tx, rx) = crossbeam_channel::unbounded();
        let thread_slots = slots.clone();
        let infos = displays.to_vec();
        let join = std::thread::Builder::new()
            .name(format!("zerorgb-disp-{device}"))
            .spawn(move || {
                Runner {
                    device,
                    infos,
                    slots: thread_slots,
                    notify,
                    events,
                    sensors,
                    plays: HashMap::new(),
                    gauges: HashMap::new(),
                }
                .run(&rx);
            })
            .map_err(|e| tracing::error!("cannot spawn display thread: {e}"))
            .ok()?;
        Some(Self {
            tx,
            slots,
            join: Some(join),
        })
    }

    pub fn set(&self, display: &str, spec: Option<Spec>) {
        let _ = self.tx.send(EngineCmd::Set {
            display: display.to_owned(),
            spec,
        });
    }

    pub fn slots(&self) -> impl Iterator<Item = (&String, &Arc<FrameSlot>)> {
        self.slots.iter()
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
    /// Set for gauges: they poll a sensor instead of walking `frames`.
    live: Option<Live>,
    /// Set for `DisplayMode::Html`.
    html: Option<HtmlPlay>,
}

struct CanvasHtmlLayer {
    layer_idx: usize,
    renderer: HtmlRenderer,
    params: serde_json::Map<String, serde_json::Value>,
    screen: ScreenCtx,
    last_key: Option<u64>,
    animations_enabled: bool,
}

struct HtmlPlay {
    renderer: HtmlRenderer,
    info: DisplayInfo,
    rotation: u16,
    screen: ScreenCtx,
    params: serde_json::Map<String, serde_json::Value>,
    animations_enabled: bool,
    fps: u32,
    tweens: HashMap<String, Option<SlotTween>>,
    started_at: Instant,
    last: Option<(u64, Instant)>,
    failing: bool,
}

/// Live gauge / panel state of one display.
struct Live {
    /// Sensor keys, one per gauge / panel slot.
    sensors: Vec<String>,
    /// Decimal precision (`0..=2`) per sensor slot.
    decimals: Vec<u8>,
    /// Per-slot value transition state.
    tweens: Vec<Option<SlotTween>>,
    /// Display's `max_fps` (clamped >= 1) used to pace intermediate transition frames.
    max_fps: u32,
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
    canvas_html_started: Instant,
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

/// A gauge, panel, or canvas renderer (all own a frame cache).
enum Renderer {
    Gauge(GaugeRenderer),
    Panel(PanelRenderer),
    Canvas(CanvasRenderer),
}

impl Renderer {
    fn needs_minute(&self) -> bool {
        match self {
            Renderer::Gauge(_) => false,
            Renderer::Panel(_) => true,
            Renderer::Canvas(r) => r.needs_minute() || r.needs_date(),
        }
    }

    fn needs_second(&self) -> bool {
        match self {
            Renderer::Canvas(r) => r.needs_second(),
            _ => false,
        }
    }

    fn frame_count(&self) -> usize {
        match self {
            Renderer::Gauge(r) => r.frame_count(),
            Renderer::Panel(r) => r.frame_count(),
            Renderer::Canvas(r) => r.frame_count(),
        }
    }

    fn frame_delay(&self, idx: usize) -> Duration {
        match self {
            Renderer::Gauge(r) => r.frame_delay(idx),
            Renderer::Panel(r) => r.frame_delay(idx),
            Renderer::Canvas(r) => r.frame_delay(idx),
        }
    }

    fn frame_at(&mut self, key: &LiveKey, idx: usize) -> Result<Arc<EncodedImage>, RenderError> {
        match self {
            Renderer::Gauge(r) => {
                r.frame_at(key.slots.first().copied().unwrap_or(GaugeKey::NONE), idx)
            }
            Renderer::Panel(r) => {
                let (minute, date) = key.minute.unwrap_or((0, 0));
                r.frame_at(
                    &PanelKey::new(minute, key.slots.clone()).with_date(date),
                    idx,
                )
            }
            Renderer::Canvas(r) => {
                let minute = r.needs_minute().then(|| key.minute.map_or(0, |m| m.0));
                let date = r.needs_date().then(|| key.minute.map_or(0, |m| m.1));
                let second = r.needs_second().then(|| key.second.unwrap_or(0));
                r.frame_at(
                    &CanvasKey::new(key.slots.clone()).with_clock(minute, second, date),
                    idx,
                )
            }
        }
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
    notify: Sender<WorkerCmd>,
    events: broadcast::Sender<Event>,
    sensors: Arc<SensorHub>,
    plays: HashMap<String, Play>,
    /// Gauge renderers (with their frame caches) by configuration, shared between displays.
    gauges: HashMap<String, Renderer>,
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

    fn alert(&self, screen: &str, message: String) {
        tracing::warn!("{}: display {screen}: {message}", self.device);
        let _ = self.events.send(Event::Alert {
            level: AlertLevel::Warning,
            message: format!("{} display {screen}: {message}", self.device),
        });
    }

    fn publish(&self, display: &str, frame: &Arc<EncodedImage>) {
        dump_frame(&self.device.to_string(), display, frame);
        if let Some(slot) = self.slots.get(display) {
            *slot.frame.lock() = Some(Arc::clone(frame));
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
            if self.plays.get(&display).is_some_and(|p| p.html.is_some()) {
                self.tick_html(&display, now);
                continue;
            }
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
        // Update any Canvas HTML layers
        if let Renderer::Canvas(canvas_r) = renderer {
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
                let t_ms = now
                    .saturating_duration_since(live.canvas_html_started)
                    .as_millis() as u64;
                for layer in &mut live.canvas_html {
                    let mut layer_ctx = ctx.clone();
                    layer_ctx.screen = layer.screen.clone();
                    layer_ctx.params = layer.params.clone();
                    let dk = layer.renderer.data_key(&layer_ctx);
                    let animated = layer.animations_enabled
                        && layer.renderer.animation_plan() != AnimationPlan::Static;
                    if animated {
                        any_animating = true;
                    }
                    if animated || layer.last_key != Some(dk) {
                        let sample_t = if animated { t_ms } else { 0 };
                        if let Ok(rgba) = layer.renderer.render_rgba(&layer_ctx, sample_t) {
                            canvas_r.set_html_overlay(layer.layer_idx, &rgba);
                            layer.last_key = Some(dk);
                        }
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
            let step = if any_animating {
                let anim_step = Duration::from_secs_f64(1.0 / f64::from(live.max_fps.max(1)));
                anim_step.min(idle_step)
            } else {
                idle_step
            };
            play.due = Some(now + step);
            if live.last.as_ref().is_some_and(|(k, _)| *k == key) && !keepalive_due {
                return;
            }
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
                    self.alert(display, e.to_string());
                }
            }
        }
    }

    fn tick_html(&mut self, display: &str, now: Instant) {
        let Some(play) = self.plays.get_mut(display) else {
            return;
        };
        let Some(html) = play.html.as_mut() else {
            return;
        };
        let snapshot = self.sensors.snapshot();
        let (ctx, tween_anim) = build_html_context_from_snapshot(
            &snapshot,
            Some(&mut html.tweens),
            html.screen.clone(),
            html.params.clone(),
            now,
        );
        let data_key = html.renderer.data_key(&ctx);
        let css_anim =
            html.animations_enabled && html.renderer.animation_plan() != AnimationPlan::Static;
        let idle_step = play.keepalive.map_or(GAUGE_POLL, |k| k.min(GAUGE_POLL));
        let step = frame_step(
            idle_step,
            css_anim.then_some(html.fps),
            tween_anim.then_some(html.info.max_fps),
        );
        play.due = Some(now + step);

        let keepalive_due = match (html.last.as_ref().map(|l| l.1), play.keepalive) {
            (Some(at), Some(k)) => now.saturating_duration_since(at) >= k,
            _ => false,
        };
        if !css_anim && html.last.as_ref().is_some_and(|(k, _)| *k == data_key) && !keepalive_due {
            return;
        }

        let t_ms = if css_anim {
            now.saturating_duration_since(html.started_at).as_millis() as u64
        } else {
            0
        };
        match html.renderer.frame(&ctx, &html.info, html.rotation, t_ms) {
            Ok(frame) => {
                html.last = Some((data_key, now));
                html.failing = false;
                self.publish(display, &frame);
            }
            Err(e) => {
                let first = !html.failing;
                html.failing = true;
                if first {
                    self.alert(display, e.to_string());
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
            self.drop_unused_gauges();
            return Ok(());
        };
        if self.plays.get(display).is_some_and(|p| p.spec == spec) {
            return Ok(());
        }
        let Some(info) = self.infos.iter().find(|d| d.id == display).cloned() else {
            return Ok(());
        };
        match &spec.mode {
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
                let sensors = vec![sensor.clone()];
                let rotation = spec.rotation;
                self.apply_live(display, &info, spec.clone(), sensors, || {
                    let params = GaugeParams::new(
                        style,
                        sensor,
                        label.as_deref(),
                        *min,
                        *max,
                        *accent,
                        *background_color,
                        background.as_deref(),
                    )?
                    .with_look(*accent_end, *text_color, sublabel.as_deref());
                    GaugeRenderer::new(&info, params, rotation).map(Renderer::Gauge)
                });
                return Ok(());
            }
            DisplayMode::Panel {
                layout,
                sensors,
                accent,
                background_color,
                background,
                widgets,
            } => {
                let rotation = spec.rotation;
                let params = PanelParams::new(
                    layout,
                    sensors,
                    *accent,
                    *background_color,
                    background.as_deref(),
                )
                .and_then(|p| p.with_widgets(widgets));
                let slots = params
                    .as_ref()
                    .map(|p| p.sensors.clone())
                    .unwrap_or_default();
                self.apply_live(display, &info, spec.clone(), slots, || {
                    PanelRenderer::new(&info, params?, rotation).map(Renderer::Panel)
                });
                return Ok(());
            }
            DisplayMode::Canvas {
                background_color,
                layers,
            } => {
                let rotation = spec.rotation;
                let params = CanvasParams::new(*background_color, layers.clone());
                let slots = params
                    .as_ref()
                    .map(CanvasParams::sensors)
                    .unwrap_or_default();
                let decimals = params
                    .as_ref()
                    .map(CanvasParams::slot_decimals)
                    .unwrap_or_default();
                self.apply_live_with_decimals(
                    display,
                    &info,
                    spec.clone(),
                    slots,
                    decimals,
                    || CanvasRenderer::new(&info, params?, rotation).map(Renderer::Canvas),
                );
                return Ok(());
            }
            DisplayMode::Html { theme, params } => {
                let pkg = match load_html_theme_pkg(theme) {
                    Ok(p) => p,
                    Err(e) => {
                        self.alert(display, e);
                        self.plays.remove(display);
                        self.drop_unused_gauges();
                        return Ok(());
                    }
                };
                let merged_params = pkg.manifest.merged_params(params);
                let animations_enabled = merged_params
                    .get("__animations")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true);
                let default_fps = pkg.manifest.fps.unwrap_or(10);
                let requested_fps = merged_params
                    .get("__fps")
                    .and_then(serde_json::Value::as_u64)
                    .map_or(default_fps, |v| v as u32);
                let fps = requested_fps.min(info.max_fps).clamp(1, MAX_HTML_FPS);
                let (w, h) = upright_dimensions(&info, spec.rotation);
                let screen = ScreenCtx {
                    width: w,
                    height: h,
                    round: info.shape == DisplayShape::Circle,
                };
                let renderer = match HtmlRenderer::new(pkg, screen.clone(), fps) {
                    Ok(r) => r,
                    Err(e) => {
                        self.alert(display, e.to_string());
                        self.plays.remove(display);
                        self.drop_unused_gauges();
                        return Ok(());
                    }
                };
                let keepalive = info
                    .keepalive_ms
                    .map(|ms| Duration::from_millis(u64::from(ms)));
                let rot = spec.rotation;
                self.plays.insert(
                    display.to_owned(),
                    Play {
                        spec,
                        frames: Vec::new(),
                        next_idx: 0,
                        due: Some(Instant::now()),
                        keepalive,
                        live: None,
                        html: Some(HtmlPlay {
                            renderer,
                            info,
                            rotation: rot,
                            screen,
                            params: merged_params,
                            animations_enabled,
                            fps,
                            tweens: HashMap::new(),
                            started_at: Instant::now(),
                            last: None,
                            failing: false,
                        }),
                    },
                );
                self.drop_unused_gauges();
                return Ok(());
            }
            _ => {}
        }
        let cancel = || !rx.is_empty();
        let rendered = match &spec.mode {
            DisplayMode::Off => zerorgb_display::render_solid(&info, Rgb::BLACK).map(single),
            DisplayMode::Color { color } => {
                zerorgb_display::render_solid(&info, *color).map(single)
            }
            DisplayMode::Gauge { .. }
            | DisplayMode::Panel { .. }
            | DisplayMode::Canvas { .. }
            | DisplayMode::Html { .. } => {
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
                if let Some(w) = &m.warning {
                    self.alert(display, w.clone());
                }
                m.frames
            }),
        };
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
                        html: None,
                    },
                );
                self.drop_unused_gauges();
                Ok(())
            }
            Err(RenderError::Cancelled) => Err(RenderError::Cancelled),
            Err(e) => {
                self.alert(display, e.to_string());
                Ok(())
            }
        }
    }
}

impl Runner {
    /// Start a live screen (gauge or panel) whose renderer is built by `build` unless a screen
    /// with identical settings already owns one.
    fn apply_live(
        &mut self,
        display: &str,
        info: &DisplayInfo,
        spec: Spec,
        sensors: Vec<String>,
        build: impl FnOnce() -> Result<Renderer, RenderError>,
    ) {
        let decimals = vec![0; sensors.len()];
        self.apply_live_with_decimals(display, info, spec, sensors, decimals, build);
    }

    fn apply_live_with_decimals(
        &mut self,
        display: &str,
        info: &DisplayInfo,
        spec: Spec,
        sensors: Vec<String>,
        decimals: Vec<u8>,
        build: impl FnOnce() -> Result<Renderer, RenderError>,
    ) {
        // Screens with the same panel geometry and settings share one renderer + cache.
        let renderer = format!(
            "{}x{} {:?} {:?} off{} {:?} rot{}",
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
                    self.alert(display, e.to_string());
                    self.plays.remove(display);
                    self.drop_unused_gauges();
                    return;
                }
            }
        }
        let canvas_html = match self.gauges.get(&renderer) {
            Some(Renderer::Canvas(canvas_r)) => canvas_r
                .html_layers()
                .into_iter()
                .filter_map(|(layer_idx, theme, w, h)| {
                    let layer_params = match &canvas_r.params().layers.get(layer_idx)?.kind {
                        zerorgb_core::display::CanvasLayerKind::Html { params, .. } => {
                            params.clone()
                        }
                        _ => serde_json::Map::new(),
                    };
                    let pkg = load_html_theme_pkg(&theme).ok()?;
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
                        .unwrap_or(10)
                        .min(info.max_fps)
                        .clamp(1, MAX_HTML_FPS);
                    let html_r = HtmlRenderer::new(pkg, screen.clone(), fps).ok()?;
                    Some(CanvasHtmlLayer {
                        layer_idx,
                        renderer: html_r,
                        params: merged,
                        screen,
                        last_key: None,
                        animations_enabled,
                    })
                })
                .collect(),
            _ => Vec::new(),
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
                    max_fps: info.max_fps.max(1),
                    sensors,
                    decimals,
                    renderer,
                    last: None,
                    failing: false,
                    canvas_html,
                    canvas_html_tweens: HashMap::new(),
                    canvas_html_started: Instant::now(),
                }),
                html: None,
            },
        );
        self.drop_unused_gauges();
    }

    fn drop_unused_gauges(&mut self) {
        let used: std::collections::HashSet<&str> = self
            .plays
            .values()
            .filter_map(|p| p.live.as_ref().map(|l| l.renderer.as_str()))
            .collect();
        self.gauges.retain(|k, _| used.contains(k.as_str()));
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

/// Upright JPEG preview (longer edge at most `max_edge`) of a gauge or panel mode with the
/// current sensor readings, falling back to example values for sensors without a fresh reading.
/// `Ok(None)` for every other mode.
pub fn preview_live_jpeg(
    sensors: &SensorHub,
    info: &DisplayInfo,
    mode: &DisplayMode,
    rotation: u16,
    max_edge: u32,
) -> Result<Option<Vec<u8>>, RenderError> {
    let snapshot = sensors.snapshot();
    let now = Instant::now();
    let read = |s: &str| -> (f32, SensorUnit) {
        snapshot
            .fresh(s, SENSOR_MAX_AGE, now)
            .and_then(|v| snapshot.readings.get(s).map(|r| (v, r.unit)))
            .unwrap_or_else(|| sample_reading(s))
    };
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
            let params = GaugeParams::new(
                style,
                sensor,
                label.as_deref(),
                *min,
                *max,
                *accent,
                *background_color,
                background.as_deref(),
            )?
            .with_look(*accent_end, *text_color, sublabel.as_deref());
            zerorgb_display::preview_gauge_jpeg(
                info,
                &params,
                rotation,
                Some(read(sensor)),
                max_edge,
            )
            .map(Some)
        }
        DisplayMode::Panel {
            layout,
            sensors: keys,
            accent,
            background_color,
            background,
            widgets,
        } => {
            let params = PanelParams::new(
                layout,
                keys,
                *accent,
                *background_color,
                background.as_deref(),
            )?
            .with_widgets(widgets)?;
            let slots = params
                .sensors
                .iter()
                .map(|s| GaugeKey::from_reading(Some(read(s))))
                .collect();
            let (minute, date, _) = local_clock();
            let key = PanelKey::new(minute, slots).with_date(date);
            zerorgb_display::preview_panel_jpeg(info, &params, rotation, &key, max_edge).map(Some)
        }
        DisplayMode::Canvas {
            background_color,
            layers,
        } => {
            let params = CanvasParams::new(*background_color, layers.clone())?;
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
            zerorgb_display::preview_canvas_jpeg(info, &params, rotation, &key, max_edge).map(Some)
        }
        DisplayMode::Html { theme, params } => {
            let pkg = load_html_theme_pkg(theme).map_err(RenderError::Invalid)?;
            let merged = pkg.manifest.merged_params(params);
            let (w, h) = upright_dimensions(info, rotation);
            let screen = ScreenCtx {
                width: w,
                height: h,
                round: info.shape == DisplayShape::Circle,
            };
            let (ctx, _) = build_html_context_from_snapshot(&snapshot, None, screen, merged, now);
            let (jpeg, _) = preview_html_jpeg(pkg, &ctx, 0, 85)
                .map_err(|e| RenderError::Invalid(e.to_string()))?;
            Ok(Some(jpeg))
        }
        _ => Ok(None),
    }
}

/// Debug aid: when `ZERORGB_DUMP_FRAMES` names a directory (or `<config>/zerorgb/dump-frames` exists), the latest frame handed to each
/// display is written there as `<display>.jpg` (JPEG) or `<display>.raw` (anything else).
/// True when frame dumping / delivery statistics were requested (see [`dump_frame`]).
pub(crate) fn diagnostics_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| dump_dir().is_some())
}

fn dump_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ZERORGB_DUMP_FRAMES") {
        return Some(PathBuf::from(dir));
    }
    let marker = directories::BaseDirs::new()?
        .config_dir()
        .join("zerorgb")
        .join("dump-frames");
    marker.is_dir().then_some(marker)
}

fn dump_frame(device: &str, display: &str, frame: &EncodedImage) {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let Some(dir) = DIR.get_or_init(dump_dir) else {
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

fn upright_dimensions(info: &DisplayInfo, rotation: u16) -> (u32, u32) {
    let total = (rotation + info.rotation_offset) % 360;
    if total == 90 || total == 270 {
        (info.height.max(1), info.width.max(1))
    } else {
        (info.width.max(1), info.height.max(1))
    }
}

pub fn default_html_themes_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.config_dir().join("zerorgb").join("html-themes"))
}

pub fn load_html_theme_pkg(id: &str) -> Result<ThemePackage, String> {
    if let Some(dir) = default_html_themes_dir() {
        let theme_dir = dir.join(id);
        if theme_dir.join("theme.html").is_file() {
            return load_theme(&theme_dir).map_err(|e| e.to_string());
        }
    }
    load_example_theme(id).ok_or_else(|| format!("html theme not found: {id}"))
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
}
