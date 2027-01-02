//! One worker thread per device. The worker exclusively owns the `DeviceDriver`; all other
//! threads talk to it through a crossbeam channel and read its telemetry from shared state.

use crate::display::{BackgroundOutput, DisplayEngine, Spec};
use crate::h264::H264Clip;
use crate::state::{Desired, Telemetry};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use zerorgb_api::{AlertLevel, DeviceStatus, Event, FanState};
use zerorgb_core::color_correction::ColorCorrectionLut;
use zerorgb_core::device::{DeviceId, DeviceInfo, ZoneKind, HARDWARE_EFFECT_PREFIX};
use zerorgb_core::display::DisplayMode;
use zerorgb_core::lighting::LightingMode;
use zerorgb_core::lighting::ZoneFlip;
use zerorgb_core::sensor::{keys, SensorReading, SensorSnapshot, SensorUnit};
use zerorgb_core::{DeviceDriver, Error, FanCalibration, LightingFrame, Result, Rgb};
use zerorgb_engine::effects::{create_renderer, create_renderer_with, Effect, RenderContext};
use zerorgb_engine::fan::FanEvaluator;
use zerorgb_engine::signals::{SignalHub, Subscription};

const FAN_TICK: Duration = Duration::from_secs(1);
/// Re-send an unchanged duty at least this often (some controllers revert on silence).
const FAN_RESEND: Duration = Duration::from_secs(5);
/// Tell the user about a channel that failed this many times in a row (a single failure is
/// usually a busy bus).
const FAN_ALERT_AFTER: u32 = 3;
/// A fan measurement slows fans down; above this CPU temperature (°C) it stops at once.
const CALIBRATION_MAX_CPU: f32 = 85.0;
const MAX_FPS: u32 = 60;
const MAX_RENDER_BACKOFF: Duration = Duration::from_secs(30);

pub(crate) struct ReadDirectReq {
    pub zone: String,
    pub reply: std::sync::mpsc::Sender<Result<Option<Vec<Rgb>>>>,
    pub cancelled: Arc<AtomicBool>,
}

pub(crate) enum WorkerCmd {
    Apply(Desired),
    /// The display engine put a frame into the slot of this display.
    DisplayReady,
    /// Read the colours a zone currently shows (`DeviceDriver::read_direct`) and answer on the
    /// channel. Runs between renders, on the worker thread that owns the driver.
    ReadDirect(ReadDirectReq),
    /// Start measuring the fans, or stop it.
    CalibrateFans {
        stop: bool,
    },
    Stop,
}

/// Messages from workers to the manager thread.
pub(crate) enum WorkerNote {
    /// Status changed (Online <-> Error); manager emits `StateChanged`.
    StatusChanged(DeviceId),
    /// The worker exited because the device is gone.
    Gone(DeviceId, u64),
    /// The fans were measured; the driver is recreated to use the results.
    Calibrated(DeviceId),
}

/// Shared list of plugin-effect providers; read when a zone creates its renderer.
pub(crate) type EffectProviders =
    Arc<parking_lot::RwLock<Vec<Arc<dyn zerorgb_engine::effects::EffectProvider>>>>;

pub(crate) struct WorkerCtx {
    pub driver: Box<dyn DeviceDriver>,
    pub info: DeviceInfo,
    pub rx: Receiver<WorkerCmd>,
    /// Sender side of `rx`, handed to the display engine so it can wake the worker.
    pub self_tx: Sender<WorkerCmd>,
    pub notes: Sender<crate::ManagerMsg>,
    pub events: broadcast::Sender<Event>,
    pub telemetry: Arc<Mutex<Telemetry>>,
    pub desired: Desired,
    /// Unique per spawned worker; lets the manager ignore notes from stale workers.
    pub generation: u64,
    /// System sensors merged into every fan evaluation.
    pub sensors: Arc<crate::sensors::SensorHub>,
    /// Live signals; zones subscribe only for the signals their effect declares.
    pub signals: SignalHub,
    /// Plugin effects.
    pub effects: EffectProviders,
    /// True while the worker is executing a driver call (write/read/tick).
    pub busy: Arc<AtomicBool>,
    /// Runtime-side cache of `read_direct` results per zone.
    pub direct_cache: Arc<std::sync::RwLock<HashMap<String, Vec<Rgb>>>>,
    /// Disk cache directory for transcoded H.264 backgrounds.
    pub h264_cache_dir: PathBuf,
    /// Directory where installed/custom HTML widgets live.
    pub widgets_dir: Option<PathBuf>,
    /// Optional debug frame-dump directory (`<config_dir>/dump-frames`).
    pub dump_frames_dir: Option<PathBuf>,
}

struct BusyGuard<'a>(&'a AtomicBool);

impl<'a> BusyGuard<'a> {
    fn enter(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::Release);
        Self(flag)
    }
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Run a driver call, turning a panic into an error so a buggy plugin cannot kill the worker.
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(Error::Other("driver panicked".into())))
}

struct ZoneRender {
    mode: LightingMode,
    effect: Box<dyn Effect>,
    /// Signals the effect reads; dropped (stopping idle sources) when the zone changes.
    _subs: Vec<Subscription>,
    started: Instant,
    buf: Vec<Rgb>,
    /// Zone dimensions when it is a matrix (effects may draw in 2D).
    matrix: Option<(u32, u32)>,
    /// Per-LED screen positions the zone declares (effects may follow the screen).
    positions: Option<Vec<[f32; 2]>>,
    /// Layout mirroring applied to a matrix zone's output (positions are already mirrored).
    flip: ZoneFlip,
    /// Static output already delivered to the device.
    sent: bool,
    /// The device runs this mode by itself (`apply_hardware_mode` returned `Ok(true)`):
    /// no frames are streamed to the zone.
    hardware: bool,
}

impl ZoneRender {
    /// Does this zone still need frames sent to the device?
    fn wants_frame(&self) -> bool {
        !self.hardware && (!self.effect.is_static() || !self.sent)
    }
}

struct FanChan {
    evaluator: FanEvaluator,
    policy_key: Option<String>,
    last_sent: Option<u8>,
    last_sent_at: Option<Instant>,
    in_fallback: bool,
    /// Failed driver calls in a row.
    failures: u32,
    /// We set a duty that the driver has not released yet.
    controlled: bool,
    rpm: Option<u32>,
    reason: Option<String>,
}

struct H264StreamState {
    clip: H264Clip,
    chunk_bytes: usize,
    poll_interval: Duration,
    offset: usize,
    wait_started: Option<Instant>,
    next_at: Instant,
}

/// What the worker knows about one screen.
#[derive(Default)]
struct DisplayRun {
    spec: Option<Spec>,
    /// Last brightness handed to the driver.
    brightness: Option<u8>,
    /// Send statistics for the current reporting window.
    stats: SendStats,
    /// The last `display_frame` failed (log once per streak).
    failing: bool,
    /// Hardware two-layer mode failed for the current spec; fell back to full-frame JPEG.
    layers_fallback: bool,
    /// Active H.264 background stream, if streaming.
    h264: Option<H264StreamState>,
    /// Pending overlay PNG waiting for `next_overlay_at`.
    pending_overlay: Option<Arc<Vec<u8>>>,
    /// Earliest time the next overlay PNG may be pushed (from `overlay_max_fps`).
    next_overlay_at: Option<Instant>,
    /// True if hardware layers were used on this screen (so switching away stops/clears them).
    layers_active: bool,
    /// True once frames have been pushed for a non-Off mode so turning Off/None triggers VM GC.
    needs_idle_gc: bool,
}

fn next_display_deadline(displays: &HashMap<String, DisplayRun>) -> Option<Instant> {
    displays
        .values()
        .flat_map(|run| {
            let ov = run
                .pending_overlay
                .as_ref()
                .map(|_| run.next_overlay_at.unwrap_or_else(Instant::now));
            let h264 = run.h264.as_ref().map(|h| h.next_at);
            ov.into_iter().chain(h264)
        })
        .min()
}

pub(crate) fn run(mut ctx: WorkerCtx) {
    let id = ctx.info.id.clone();
    let fps = ctx.info.max_fps.clamp(1, MAX_FPS);
    let frame = Duration::from_secs_f64(1.0 / f64::from(fps));
    let mut zones: HashMap<String, ZoneRender> = HashMap::new();
    let mut fans: HashMap<String, FanChan> = HashMap::new();
    let mut next_render = Instant::now();
    let mut next_fan = Instant::now();
    let mut render_backoff = Duration::ZERO;
    let mut gone = false;
    let engine = if ctx.info.displays.is_empty() {
        None
    } else {
        DisplayEngine::spawn(
            id.clone(),
            &ctx.info.displays,
            ctx.self_tx.clone(),
            ctx.events.clone(),
            Arc::clone(&ctx.sensors),
            crate::display::DisplayPaths {
                h264_cache: ctx.h264_cache_dir.clone(),
                widgets: ctx.widgets_dir.clone(),
                dump_frames: ctx.dump_frames_dir.clone(),
            },
        )
    };
    let mut displays: HashMap<String, DisplayRun> = HashMap::new();
    let busy_flag = Arc::clone(&ctx.busy);
    let mut lut = ctx.desired.color_correction.lut();

    {
        let _busy = BusyGuard::enter(&busy_flag);
        if let Err(Error::Disconnected) = sync_zones(&mut ctx, &mut zones, &lut, false) {
            gone = true;
        }
        if !gone {
            if let Err(Error::Disconnected) =
                sync_displays(&mut ctx, engine.as_ref(), &mut displays)
            {
                gone = true;
            }
        }
    }

    'outer: loop {
        if gone {
            break;
        }
        // Sleep until the next deadline or a command.
        let now = Instant::now();
        let render_due = zones.values().any(ZoneRender::wants_frame);
        let mut deadline = if render_due {
            next_render.min(next_fan)
        } else {
            next_fan
        };
        if let Some(disp_due) = next_display_deadline(&displays) {
            deadline = deadline.min(disp_due);
        }
        let wait = deadline.saturating_duration_since(now);
        match ctx.rx.recv_timeout(wait) {
            Ok(cmd) => match process_commands(
                &mut ctx,
                cmd,
                &mut zones,
                &mut displays,
                engine.as_ref(),
                &mut lut,
                &mut next_render,
                &mut next_fan,
                render_backoff,
            ) {
                Ok(true) => {}
                Ok(false) => break 'outer,
                Err(Error::Disconnected) => {
                    gone = true;
                    break 'outer;
                }
                Err(_) => {}
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        // Drain any commands that arrived while `sync_zones` / `sync_displays` ran so we
        // coalesce to the latest mode before rendering.
        while let Ok(cmd) = ctx.rx.try_recv() {
            match process_commands(
                &mut ctx,
                cmd,
                &mut zones,
                &mut displays,
                engine.as_ref(),
                &mut lut,
                &mut next_render,
                &mut next_fan,
                render_backoff,
            ) {
                Ok(true) => {}
                Ok(false) => break 'outer,
                Err(Error::Disconnected) => {
                    gone = true;
                    break 'outer;
                }
                Err(_) => {}
            }
        }

        if let Some(engine) = &engine {
            let _busy = BusyGuard::enter(&busy_flag);
            if let Err(Error::Disconnected) = pump_displays(&mut ctx, engine, &mut displays) {
                gone = true;
                break;
            }
        }

        let now = Instant::now();
        if now >= next_render && zones.values().any(ZoneRender::wants_frame) {
            let res = {
                let _busy = BusyGuard::enter(&busy_flag);
                render(&mut ctx, &mut zones, &lut, now)
            };
            match res {
                Ok(()) => {
                    if !render_backoff.is_zero() {
                        render_backoff = Duration::ZERO;
                        set_status(&ctx, DeviceStatus::Online);
                    }
                    next_render += frame;
                    if next_render < now {
                        next_render = now + frame;
                    }
                }
                Err(Error::Disconnected) => {
                    gone = true;
                    break;
                }
                Err(e) => {
                    render_backoff = if render_backoff.is_zero() {
                        Duration::from_secs(1)
                    } else {
                        (render_backoff * 2).min(MAX_RENDER_BACKOFF)
                    };
                    tracing::warn!("{id}: render failed: {e}; retrying in {render_backoff:?}");
                    set_status(&ctx, DeviceStatus::Error(e.to_string()));
                    zones
                        .values_mut()
                        .filter(|z| !z.hardware)
                        .for_each(|z| z.sent = false);
                    next_render = now + render_backoff;
                }
            }
        }

        if now >= next_fan {
            let _busy = BusyGuard::enter(&busy_flag);
            match guarded(|| ctx.driver.tick()) {
                Err(Error::Disconnected) => {
                    gone = true;
                    break;
                }
                Err(e) => tracing::debug!("{id}: tick failed: {e}"),
                Ok(()) => {}
            }
            if let Err(Error::Disconnected) = fan_tick(&mut ctx, &mut fans, now) {
                gone = true;
                break;
            }
            next_fan = now + FAN_TICK;
        }
    }

    if gone {
        tracing::info!("{id}: device disconnected");
    } else {
        // Clean stop: leave the device in a sane standalone state.
        let _ = guarded(|| {
            ctx.driver.shutdown();
            Ok(())
        });
    }
    if gone {
        let _ = ctx.notes.send(crate::ManagerMsg::Worker(WorkerNote::Gone(
            id,
            ctx.generation,
        )));
    }
}

fn handle_read_direct(ctx: &mut WorkerCtx, req: ReadDirectReq) {
    if req.cancelled.load(Ordering::Acquire) {
        return;
    }
    let busy_flag = Arc::clone(&ctx.busy);
    let _busy = BusyGuard::enter(&busy_flag);
    let res = guarded(|| ctx.driver.read_direct(&req.zone));
    if let Ok(Some(ref colors)) = res {
        if let Ok(mut guard) = ctx.direct_cache.write() {
            guard.insert(req.zone, colors.clone());
        }
    }
    let _ = req.reply.send(res);
}

#[allow(clippy::too_many_arguments)]
fn process_commands(
    ctx: &mut WorkerCtx,
    first: WorkerCmd,
    zones: &mut HashMap<String, ZoneRender>,
    displays: &mut HashMap<String, DisplayRun>,
    engine: Option<&DisplayEngine>,
    lut: &mut ColorCorrectionLut,
    next_render: &mut Instant,
    next_fan: &mut Instant,
    render_backoff: Duration,
) -> Result<bool> {
    let mut desired: Option<Desired> = None;
    let mut reads = Vec::new();
    let mut calibrate = None;
    let mut push = |cmd: WorkerCmd| -> bool {
        match cmd {
            WorkerCmd::Apply(d) => desired = Some(d),
            WorkerCmd::DisplayReady => {}
            WorkerCmd::ReadDirect(req) => reads.push(req),
            WorkerCmd::CalibrateFans { stop } => calibrate = Some(stop),
            WorkerCmd::Stop => return false,
        }
        true
    };
    if !push(first) {
        return Ok(false);
    }
    while let Ok(cmd) = ctx.rx.try_recv() {
        if !push(cmd) {
            return Ok(false);
        }
    }

    for req in reads {
        handle_read_direct(ctx, req);
    }

    if let Some(stop) = calibrate {
        if stop {
            ctx.driver.stop_fan_calibration("stopped by the user");
        } else if let Err(e) = guarded(|| ctx.driver.start_fan_calibration()) {
            calibration_alert(ctx, Some(&e.to_string()));
        }
        *next_fan = (*next_fan).min(Instant::now());
    }

    if let Some(d) = desired {
        let flip_changed = d.flip != ctx.desired.flip;
        let corr_changed = d.color_correction != ctx.desired.color_correction;
        if corr_changed {
            *lut = d.color_correction.lut();
        }
        let corr_changed = corr_changed || flip_changed;
        ctx.desired = d;
        {
            let busy_flag = Arc::clone(&ctx.busy);
            let _busy = BusyGuard::enter(&busy_flag);
            sync_zones(ctx, zones, lut, corr_changed)?;
            sync_displays(ctx, engine, displays)?;
        }
        if render_backoff.is_zero() {
            *next_render = (*next_render).min(Instant::now());
        }
        *next_fan = (*next_fan).min(Instant::now());
    }
    Ok(true)
}

/// Compare the desired screen states with what was handed to the engine / driver and push the
/// differences: new specs go to the engine (which renders off-thread), brightness goes to the driver.
/// Only `Error::Disconnected` is returned.
fn sync_displays(
    ctx: &mut WorkerCtx,
    engine: Option<&DisplayEngine>,
    runs: &mut HashMap<String, DisplayRun>,
) -> Result<()> {
    let Some(engine) = engine else { return Ok(()) };
    let infos = ctx.info.displays.clone();
    for d in infos {
        let run = runs.entry(d.id.clone()).or_default();
        let desired = ctx.desired.displays.get(&d.id).cloned().flatten();
        let Some(state) = desired else {
            if run.spec.take().is_some() {
                engine.set(&d.id, None);
            }
            if run.h264.take().is_some() || run.layers_active {
                let _ = guarded(|| ctx.driver.stop_display_h264(&d.id));
                run.layers_active = false;
            }
            if run.needs_idle_gc {
                ctx.driver.display_idle(&d.id);
                run.needs_idle_gc = false;
            }
            run.pending_overlay = None;
            run.next_overlay_at = None;
            run.layers_fallback = false;
            continue;
        };
        let spec = Spec {
            mode: state.mode.clone(),
            rotation: state.rotation,
            hardware_layers: state.use_hardware_layers(&d),
        };
        if run.spec.as_ref() != Some(&spec) {
            run.layers_fallback = false;
            run.h264 = None;
            run.pending_overlay = None;
            run.next_overlay_at = None;
            if !matches!(spec.mode, DisplayMode::Off) {
                run.needs_idle_gc = true;
            }
            engine.set(&d.id, Some(spec.clone()));
            run.spec = Some(spec);
        }
        if d.has_brightness {
            let want = if matches!(state.mode, DisplayMode::Off) {
                0
            } else {
                state.brightness.min(100)
            };
            if run.brightness != Some(want) {
                match guarded(|| ctx.driver.set_display_brightness(&d.id, want)) {
                    Ok(()) => {
                        run.brightness = Some(want);
                    }
                    Err(Error::Disconnected) => return Err(Error::Disconnected),
                    Err(e) => {
                        tracing::warn!(
                            "{}: display {}: set brightness failed: {e}",
                            ctx.info.id,
                            d.id
                        );
                        let device = ctx.info.id.to_string();
                        let err_s = e.to_string();
                        let _ = ctx.events.send(
                            Event::alert_with_key(
                                AlertLevel::Warning,
                                "alerts.display.brightnessFailed",
                                format!("{device} display {}: brightness failed: {err_s}", d.id),
                            )
                            .with_params([
                                ("device", device.as_str()),
                                ("display", d.id.as_str()),
                                ("error", err_s.as_str()),
                            ]),
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn fallback_to_single_layer(
    ctx: &mut WorkerCtx,
    engine: &DisplayEngine,
    screen: &str,
    run: &mut DisplayRun,
    err: Error,
) {
    tracing::warn!(
        "{}: display {screen}: hardware layers failed ({err}), falling back to full-frame JPEG",
        ctx.info.id
    );
    let device = ctx.info.id.to_string();
    let err_s = err.to_string();
    let _ = ctx.events.send(
        Event::alert_with_key(
            AlertLevel::Warning,
            "alerts.display.hardwareLayersFallback",
            format!(
                "{device} display {screen}: hardware layers failed ({err_s}), falling back to full-frame JPEG"
            ),
        )
        .with_params([
            ("device", device.as_str()),
            ("display", screen),
            ("error", err_s.as_str()),
        ]),
    );
    run.layers_fallback = true;
    run.h264 = None;
    run.pending_overlay = None;
    run.next_overlay_at = None;
    if run.layers_active {
        let _ = guarded(|| ctx.driver.stop_display_h264(screen));
        run.layers_active = false;
    }
    engine.fallback_single_layer(screen);
}

/// Hand ready frames (full-frame, or interleaved two-layer background + overlay) to the driver.
fn pump_displays(
    ctx: &mut WorkerCtx,
    engine: &DisplayEngine,
    runs: &mut HashMap<String, DisplayRun>,
) -> Result<()> {
    const DEFAULT_H264_POLL_MS: u32 = 50;
    // Allow up to 10s for a display's H.264 buffer to drain when short clips queue fast.
    const H264_BUFFER_TIMEOUT: Duration = Duration::from_secs(10);

    for (screen, slot) in engine.slots() {
        let run = runs.entry(screen.clone()).or_default();
        if run.spec.is_none() {
            let _ = slot.take();
            if let Some(layer_slot) = engine.layer_slot(screen) {
                layer_slot.clear();
            }
            continue;
        }
        if let Some(frame) = slot.take() {
            if run.h264.take().is_some() || run.layers_active {
                let _ = guarded(|| ctx.driver.stop_display_h264(screen));
                run.layers_active = false;
            }
            run.pending_overlay = None;
            run.next_overlay_at = None;
            let sent_at = Instant::now();
            let result = guarded(|| ctx.driver.display_frame(screen, &frame));
            if result.is_ok() {
                run.stats.record(
                    screen,
                    &ctx.info.id,
                    frame.data.len(),
                    sent_at.elapsed(),
                    ctx.dump_frames_dir.as_deref(),
                );
            }
            if run
                .spec
                .as_ref()
                .is_some_and(|s| matches!(s.mode, DisplayMode::Off))
            {
                if run.needs_idle_gc {
                    ctx.driver.display_idle(screen);
                    run.needs_idle_gc = false;
                }
            } else {
                run.needs_idle_gc = true;
            }
            match result {
                Ok(()) => run.failing = false,
                Err(Error::Disconnected) => return Err(Error::Disconnected),
                Err(e) => {
                    if !run.failing {
                        run.failing = true;
                        tracing::warn!("{}: display {screen}: frame failed: {e}", ctx.info.id);
                        let device = ctx.info.id.to_string();
                        let err_s = e.to_string();
                        let _ = ctx.events.send(
                            Event::alert_with_key(
                                AlertLevel::Warning,
                                "alerts.display.frameFailed",
                                format!("{device} display {screen}: {err_s}"),
                            )
                            .with_params([
                                ("device", device.as_str()),
                                ("display", screen),
                                ("error", err_s.as_str()),
                            ]),
                        );
                    }
                }
            }
            continue;
        }

        let Some(layer_slot) = engine.layer_slot(screen) else {
            continue;
        };
        if run.layers_fallback {
            layer_slot.clear();
            continue;
        }

        if let Some(bg) = layer_slot.take_background() {
            match bg {
                BackgroundOutput::Static(img) => {
                    run.h264 = None;
                    let res = guarded(|| ctx.driver.display_background_frame(screen, &img));
                    match res {
                        Ok(()) => {
                            run.layers_active = true;
                            run.failing = false;
                        }
                        Err(Error::Disconnected) => return Err(Error::Disconnected),
                        Err(e) => {
                            fallback_to_single_layer(ctx, engine, screen, run, e);
                        }
                    }
                }
                BackgroundOutput::H264(clip) => {
                    let layers_cap = ctx
                        .info
                        .displays
                        .iter()
                        .find(|d| d.id == *screen)
                        .and_then(|d| d.layers.as_ref());
                    let Some(chunk_bytes) = layers_cap
                        .and_then(|l| l.h264_chunk_bytes)
                        .filter(|&v| v > 0)
                        .map(|v| v as usize)
                    else {
                        fallback_to_single_layer(
                            ctx,
                            engine,
                            screen,
                            run,
                            Error::InvalidArgument(
                                "display h264 layer missing h264_chunk_bytes".into(),
                            ),
                        );
                        continue;
                    };
                    let poll_interval = Duration::from_millis(u64::from(
                        layers_cap
                            .and_then(|l| l.h264_poll_ms)
                            .unwrap_or(DEFAULT_H264_POLL_MS),
                    ));
                    let res = guarded(|| ctx.driver.start_display_h264(screen, clip.fps));
                    match res {
                        Ok(()) => {
                            run.layers_active = true;
                            run.failing = false;
                            run.h264 = Some(H264StreamState {
                                clip,
                                chunk_bytes,
                                poll_interval,
                                offset: 0,
                                wait_started: None,
                                next_at: Instant::now(),
                            });
                        }
                        Err(Error::Disconnected) => return Err(Error::Disconnected),
                        Err(e) => {
                            fallback_to_single_layer(ctx, engine, screen, run, e);
                        }
                    }
                }
            }
        }

        if let Some(ov) = layer_slot.take_overlay() {
            run.pending_overlay = Some(ov);
        }

        // Send due overlay PNG before advancing H.264 so overlay updates are never starved.
        let now = Instant::now();
        if run.pending_overlay.is_some() && run.next_overlay_at.is_none_or(|t| now >= t) {
            let png = run.pending_overlay.take().expect("checked Some");
            // Drop the I/O time of whatever ran since the last overlay (H.264 chunks, polls).
            let _ = ctx.driver.take_io_timing();
            let sent_at = Instant::now();
            let res = guarded(|| ctx.driver.display_overlay_png(screen, &png));
            if let Some(t) = ctx.driver.take_io_timing() {
                run.stats.add_io(t);
            }
            match res {
                Ok(()) => {
                    run.layers_active = true;
                    run.failing = false;
                    let cap_fps = ctx
                        .info
                        .displays
                        .iter()
                        .find(|d| d.id == *screen)
                        .and_then(|d| d.layers.as_ref())
                        .map_or(10, |l| l.overlay_max_fps)
                        .max(1);
                    let gap = Duration::from_secs_f64(1.0 / f64::from(cap_fps));
                    run.next_overlay_at = Some(Instant::now() + gap);
                    run.stats.record(
                        screen,
                        &ctx.info.id,
                        png.len(),
                        sent_at.elapsed(),
                        ctx.dump_frames_dir.as_deref(),
                    );
                }
                Err(Error::Disconnected) => return Err(Error::Disconnected),
                Err(e) => {
                    fallback_to_single_layer(ctx, engine, screen, run, e);
                    continue;
                }
            }
        }

        // Advance at most one H.264 chunk or flow-control poll per worker pass.
        let now = Instant::now();
        if let Some(h) = run.h264.as_mut() {
            if now >= h.next_at {
                if let Some(started) = h.wait_started {
                    match guarded(|| ctx.driver.query_display_h264_buffer(screen)) {
                        Ok(true) => {
                            h.wait_started = None;
                            h.next_at = Instant::now();
                        }
                        Ok(false) => {
                            if started.elapsed() >= H264_BUFFER_TIMEOUT {
                                fallback_to_single_layer(
                                    ctx,
                                    engine,
                                    screen,
                                    run,
                                    Error::Other("H.264 buffer stalled".into()),
                                );
                            } else {
                                h.next_at = Instant::now() + h.poll_interval;
                            }
                        }
                        Err(Error::Disconnected) => return Err(Error::Disconnected),
                        Err(e) => {
                            fallback_to_single_layer(ctx, engine, screen, run, e);
                        }
                    }
                } else {
                    let end = (h.offset + h.chunk_bytes).min(h.clip.data.len());
                    let is_last = end == h.clip.data.len();
                    let chunk = &h.clip.data[h.offset..end];
                    let bg_fps = h.clip.fps;
                    match guarded(|| ctx.driver.push_display_h264_chunk(screen, chunk, is_last)) {
                        Ok(ready) => {
                            h.offset = if is_last { 0 } else { end };
                            run.stats.record_h264_chunk(bg_fps);
                            if ready {
                                let gap = Duration::from_secs_f64(1.0 / f64::from(bg_fps.max(1)))
                                    .clamp(Duration::from_millis(30), Duration::from_millis(100));
                                h.next_at = Instant::now() + gap;
                            } else {
                                let now = Instant::now();
                                h.wait_started = Some(now);
                                h.next_at = now + h.poll_interval;
                            }
                        }
                        Err(Error::Disconnected) => return Err(Error::Disconnected),
                        Err(e) => {
                            fallback_to_single_layer(ctx, engine, screen, run, e);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn set_status(ctx: &WorkerCtx, status: DeviceStatus) {
    ctx.telemetry.lock().status = status;
    let _ = ctx
        .notes
        .send(crate::ManagerMsg::Worker(WorkerNote::StatusChanged(
            ctx.info.id.clone(),
        )));
}

fn map_mode_colors(mode: &LightingMode, lut: &ColorCorrectionLut) -> LightingMode {
    if lut.is_identity() {
        return mode.clone();
    }
    match mode {
        LightingMode::Off => LightingMode::Off,
        LightingMode::Static { color } => LightingMode::Static {
            color: lut.apply(*color),
        },
        LightingMode::Effect { effect, params } => {
            let mut mapped = params.clone();
            for c in &mut mapped.colors {
                *c = lut.apply(*c);
            }
            LightingMode::Effect {
                effect: effect.clone(),
                params: mapped,
            }
        }
        LightingMode::Direct { colors } => LightingMode::Direct {
            colors: colors.iter().map(|&c| lut.apply(c)).collect(),
        },
    }
}

/// (Re)create renderers for zones whose mode changed. Every change is first offered to the
/// driver via `apply_hardware_mode`; zones the device takes over stop receiving frames.
/// Only `Error::Disconnected` is returned; other failures are logged and raised as alerts.
fn sync_zones(
    ctx: &mut WorkerCtx,
    zones: &mut HashMap<String, ZoneRender>,
    lut: &ColorCorrectionLut,
    force_reapply: bool,
) -> Result<()> {
    let zone_list: Vec<(String, u32, ZoneKind)> = ctx
        .info
        .zones
        .iter()
        .map(|z| (z.id.clone(), z.led_count, z.kind))
        .collect();
    let mut touched = false;
    for (zone_id, led_count, kind) in zone_list {
        let positions = ctx
            .info
            .zones
            .iter()
            .find(|z| z.id == zone_id)
            .and_then(|z| z.positions.clone())
            .map(|mut p| {
                ctx.desired.flip.apply_positions(&mut p);
                p
            });
        let matrix = match kind {
            ZoneKind::Matrix { width, height } => Some((width, height)),
            _ => None,
        };
        let mode = ctx
            .desired
            .lighting
            .get(&zone_id)
            .cloned()
            .unwrap_or_default();
        if !force_reapply && zones.get(&zone_id).is_some_and(|r| r.mode == mode) {
            continue;
        }
        let device = ctx.info.id.clone();
        let alert = |ctx: &WorkerCtx, key: &str, message: String, error: Option<&str>| {
            tracing::warn!("{device}: zone {zone_id}: {message}");
            let dev_s = device.to_string();
            let mut ev = Event::alert_with_key(
                AlertLevel::Warning,
                key,
                format!("{dev_s} zone {zone_id}: {message}"),
            )
            .with_params([("device", dev_s.as_str()), ("zone", zone_id.as_str())]);
            if let Some(error) = error {
                ev = ev.with_param("error", error);
            }
            let _ = ctx.events.send(ev);
        };
        touched = true;
        let is_hw_id = matches!(&mode, LightingMode::Effect { effect, .. } if effect.starts_with(HARDWARE_EFFECT_PREFIX));
        let mapped_mode = map_mode_colors(&mode, lut);
        let mut hardware = false;
        let mut force_off = false;
        // `Direct` frames are always software; the device is never asked about them.
        if !matches!(mode, LightingMode::Direct { .. }) {
            match guarded(|| ctx.driver.apply_hardware_mode(&zone_id, &mapped_mode)) {
                Ok(true) => hardware = true,
                Ok(false) if is_hw_id => {
                    force_off = true;
                    alert(
                        ctx,
                        "alerts.lighting.hardwareEffectRejected",
                        "device did not accept its hardware effect (invalid argument), turning off"
                            .into(),
                        None,
                    );
                }
                Ok(false) => {}
                Err(Error::Disconnected) => return Err(Error::Disconnected),
                Err(e) => {
                    force_off = is_hw_id;
                    let err_s = e.to_string();
                    let (key, msg) = if is_hw_id {
                        (
                            "alerts.lighting.hardwareModeFailedOff",
                            format!("hardware mode failed: {err_s}, turning off"),
                        )
                    } else {
                        (
                            "alerts.lighting.hardwareModeFallback",
                            format!("hardware mode failed: {err_s}, rendering in software"),
                        )
                    };
                    alert(ctx, key, msg, Some(err_s.as_str()));
                }
            }
        }
        let effect = if hardware || force_off || is_hw_id {
            off_renderer()
        } else {
            let providers = ctx.effects.read().clone();
            match catch_unwind(AssertUnwindSafe(|| create_renderer_with(&mode, &providers))) {
                Ok(Ok(e)) => e,
                Ok(Err(unknown)) => {
                    tracing::warn!(
                        "{}: zone {zone_id}: unknown effect {unknown:?}, turning off",
                        ctx.info.id
                    );
                    off_renderer()
                }
                Err(_) => {
                    tracing::error!(
                        "{}: zone {zone_id}: renderer creation panicked, turning off",
                        ctx.info.id
                    );
                    off_renderer()
                }
            }
        };
        // Subscribe before `insert` drops the old zone (and its subscriptions), so a source
        // shared by old and new does not restart.
        if let Some(settings) = effect.source_settings() {
            ctx.signals.set_settings(settings);
        }
        let subs = effect
            .signals()
            .iter()
            .filter_map(|k| ctx.signals.subscribe(*k))
            .collect();
        zones.insert(
            zone_id,
            ZoneRender {
                mode,
                effect,
                _subs: subs,
                started: Instant::now(),
                buf: vec![Rgb::BLACK; led_count as usize],
                matrix,
                positions,
                flip: ctx.desired.flip,
                // A hardware zone has nothing to send; a forced-off one still gets a black frame.
                sent: hardware,
                hardware,
            },
        );
    }
    // One flush per pass lets drivers coalesce slow device traffic (e.g. one radio upload per
    // fan group instead of one per zone).
    if touched {
        match guarded(|| ctx.driver.flush_lighting()) {
            Ok(()) => {}
            Err(Error::Disconnected) => return Err(Error::Disconnected),
            Err(e) => {
                tracing::warn!("{}: flush_lighting failed: {e}", ctx.info.id);
                let device = ctx.info.id.to_string();
                let err_s = e.to_string();
                let _ = ctx.events.send(
                    Event::alert_with_key(
                        AlertLevel::Warning,
                        "alerts.lighting.flushFailed",
                        format!("{device}: applying lighting failed: {err_s}"),
                    )
                    .with_params([("device", device.as_str()), ("error", err_s.as_str())]),
                );
            }
        }
    }
    Ok(())
}

fn off_renderer() -> Box<dyn Effect> {
    struct Off;
    impl Effect for Off {
        fn render(&mut self, _ctx: &RenderContext<'_>, out: &mut [Rgb]) {
            out.fill(Rgb::BLACK);
        }
        fn is_static(&self) -> bool {
            true
        }
    }
    create_renderer(&LightingMode::Off).unwrap_or_else(|_| Box::new(Off))
}

fn render(
    ctx: &mut WorkerCtx,
    zones: &mut HashMap<String, ZoneRender>,
    lut: &ColorCorrectionLut,
    now: Instant,
) -> Result<()> {
    let mut frame = LightingFrame::default();
    let signals = ctx.signals.read();
    for (id, z) in zones.iter_mut() {
        if !z.wants_frame() {
            continue;
        }
        let t = now.saturating_duration_since(z.started).as_secs_f64();
        let ok = catch_unwind(AssertUnwindSafe(|| {
            z.effect.render(
                &RenderContext {
                    time: t,
                    signals: &signals,
                    matrix: z.matrix,
                    positions: z.positions.as_deref(),
                },
                &mut z.buf,
            );
        }))
        .is_ok();
        if !ok {
            tracing::error!("{}: zone {id}: effect panicked, turning off", ctx.info.id);
            z.effect = off_renderer();
            z.buf.fill(Rgb::BLACK);
        } else if let (Some((w, h)), false) = (z.matrix, z.flip.is_identity()) {
            z.flip.apply_matrix(&mut z.buf, w as usize, h as usize);
        }
        let corrected = if lut.is_identity() {
            z.buf.clone()
        } else {
            z.buf.iter().map(|&c| lut.apply(c)).collect()
        };
        frame.zones.insert(id.clone(), corrected);
    }
    if frame.zones.is_empty() {
        return Ok(());
    }
    guarded(|| ctx.driver.render(&frame))?;
    for id in frame.zones.keys() {
        if let Some(z) = zones.get_mut(id) {
            z.sent = true;
        }
    }
    Ok(())
}

fn calibration_alert(ctx: &WorkerCtx, error: Option<&str>) {
    let device = ctx.info.name.as_str();
    let event = match error {
        None => Event::alert_with_key(
            AlertLevel::Info,
            "alerts.fan.calibrated",
            format!("{device}: the fans have been measured"),
        ),
        Some(e) => Event::alert_with_key(
            AlertLevel::Warning,
            "alerts.fan.calibrationAborted",
            format!("{device}: measuring the fans stopped: {e}"),
        )
        .with_param("error", e),
    };
    let _ = ctx.events.send(event.with_param("device", device));
}

/// Channel being measured, if any. Stops the measurement when the CPU gets hot, and reports its
/// end.
fn watch_calibration(ctx: &mut WorkerCtx, snapshot: &SensorSnapshot) -> Option<String> {
    let error = match ctx.driver.fan_calibration()? {
        FanCalibration::Running { channel, .. } => {
            let hot = snapshot
                .readings
                .get(keys::CPU_TEMP)
                .map(|r| r.value)
                .filter(|t| *t >= CALIBRATION_MAX_CPU);
            if let Some(t) = hot {
                ctx.driver
                    .stop_fan_calibration(&format!("the CPU reached {t:.0} °C"));
            }
            return channel;
        }
        FanCalibration::Finished => None,
        FanCalibration::Aborted(reason) => Some(reason),
    };
    calibration_alert(ctx, error.as_deref());
    let note = WorkerNote::Calibrated(ctx.info.id.clone());
    let _ = ctx.notes.send(crate::ManagerMsg::Worker(note));
    None
}

fn fan_tick(ctx: &mut WorkerCtx, fans: &mut HashMap<String, FanChan>, now: Instant) -> Result<()> {
    if ctx.info.fans.is_empty() {
        return Ok(());
    }
    // System sensors first; the device's own readings (`device:<id>:<sensor>`) are added on top.
    let mut snapshot = SensorSnapshot::clone(&ctx.sensors.snapshot());
    match guarded(|| ctx.driver.read_sensors()) {
        Ok(values) => {
            for (sid, value) in values {
                let unit = ctx
                    .info
                    .sensors
                    .iter()
                    .find(|s| s.id == sid)
                    .map_or(SensorUnit::Celsius, |s| s.unit);
                let key = format!("device:{}:{sid}", ctx.info.id);
                snapshot.readings.insert(
                    key,
                    SensorReading {
                        value,
                        unit,
                        at: now,
                    },
                );
            }
        }
        Err(Error::Disconnected) => return Err(Error::Disconnected),
        Err(e) => tracing::debug!("{}: read_sensors failed: {e}", ctx.info.id),
    }

    let mut report = HashMap::new();
    let channels = ctx.info.fans.clone();
    for ch in &channels {
        let (policy, overridden) = ctx.desired.fans.get(&ch.id).cloned().unwrap_or_default();
        let st = fans.entry(ch.id.clone()).or_insert_with(|| FanChan {
            evaluator: FanEvaluator::new(),
            policy_key: None,
            last_sent: None,
            last_sent_at: None,
            in_fallback: false,
            failures: 0,
            controlled: false,
            rpm: None,
            reason: None,
        });
        // Fresh evaluator (no stale hysteresis) when the policy changes.
        let key = format!("{policy:?}");
        if st.policy_key.as_deref() != Some(key.as_str()) {
            st.evaluator = FanEvaluator::new();
            st.policy_key = Some(key);
            st.last_sent_at = None;
        }
        let Ok(decision) = catch_unwind(AssertUnwindSafe(|| {
            st.evaluator.evaluate(&policy, ch, &snapshot, now)
        })) else {
            tracing::error!("{}: fan evaluator panicked on {}", ctx.info.id, ch.id);
            continue;
        };

        let fallback = decision.reason.starts_with("fallback:");
        if fallback && !st.in_fallback {
            let device = ctx.info.id.to_string();
            let _ = ctx.events.send(
                Event::alert_with_key(
                    AlertLevel::Warning,
                    "alerts.fan.fallback",
                    format!("{device} fan {}: {}", ch.id, decision.reason),
                )
                .with_params([
                    ("device", device.as_str()),
                    ("channel", ch.id.as_str()),
                    ("reason", decision.reason.as_str()),
                ]),
            );
        } else if !fallback && st.in_fallback {
            let device = ctx.info.id.to_string();
            let _ = ctx.events.send(
                Event::alert_with_key(
                    AlertLevel::Info,
                    "alerts.fan.recovered",
                    format!("{device} fan {}: recovered ({})", ch.id, decision.reason),
                )
                .with_params([
                    ("device", device.as_str()),
                    ("channel", ch.id.as_str()),
                    ("reason", decision.reason.as_str()),
                ]),
            );
        }
        st.in_fallback = fallback;
        st.reason = Some(decision.reason.clone());

        if let Some(p) = decision.percent {
            let stale = st
                .last_sent_at
                .is_none_or(|t| now.saturating_duration_since(t) >= FAN_RESEND);
            if st.last_sent != Some(p) || stale {
                st.controlled = true;
                match guarded(|| ctx.driver.set_fan_percent(&ch.id, p)) {
                    Ok(()) => {
                        st.last_sent = Some(p);
                        st.last_sent_at = Some(now);
                        st.failures = 0;
                    }
                    Err(Error::Disconnected) => return Err(Error::Disconnected),
                    Err(e) => {
                        // Log only the first failure of a streak.
                        st.failures += 1;
                        if st.failures == 1 {
                            tracing::warn!(
                                "{}: set_fan_percent({}, {p}) failed: {e}",
                                ctx.info.id,
                                ch.id
                            );
                        }
                        let err_s = e.to_string();
                        if st.failures == FAN_ALERT_AFTER {
                            let device = ctx.info.id.to_string();
                            let _ = ctx.events.send(
                                Event::alert_with_key(
                                    AlertLevel::Warning,
                                    "alerts.fan.setFailed",
                                    format!("{device} fan {}: {err_s}", ch.id),
                                )
                                .with_params([
                                    ("device", device.as_str()),
                                    ("channel", ch.id.as_str()),
                                    ("error", err_s.as_str()),
                                ]),
                            );
                        }
                        st.reason = Some(err_s);
                        st.last_sent = None;
                        st.last_sent_at = Some(now);
                    }
                }
            }
        } else {
            st.last_sent = None;
            st.last_sent_at = None;
            if st.controlled {
                match guarded(|| ctx.driver.release_fan(&ch.id)) {
                    Ok(()) => {
                        st.controlled = false;
                        st.failures = 0;
                    }
                    Err(Error::Disconnected) => return Err(Error::Disconnected),
                    // Tried again on the next tick.
                    Err(e) => {
                        tracing::warn!("{}: release_fan({}) failed: {e}", ctx.info.id, ch.id);
                    }
                }
            }
        }
        report.insert(ch.id.clone(), (policy, overridden));
    }

    match guarded(|| ctx.driver.read_fan_rpm()) {
        Ok(rpm) => {
            for (cid, st) in fans.iter_mut() {
                st.rpm = rpm.get(cid).copied();
            }
        }
        Err(Error::Disconnected) => return Err(Error::Disconnected),
        Err(e) => tracing::debug!("{}: read_fan_rpm failed: {e}", ctx.info.id),
    }

    let calibrating = watch_calibration(ctx, &snapshot);

    let mut channels_out = HashMap::new();
    {
        let mut tel = ctx.telemetry.lock();
        for (cid, (policy, overridden)) in report {
            let st = &fans[&cid];
            let calibrating = calibrating.as_deref() == Some(cid.as_str());
            tel.fans.insert(
                cid.clone(),
                (st.last_sent, st.rpm, st.reason.clone(), calibrating),
            );
            channels_out.insert(
                cid,
                FanState {
                    policy,
                    overridden,
                    percent: st.last_sent,
                    rpm: st.rpm,
                    reason: st.reason.clone(),
                    calibrating,
                },
            );
        }
    }
    let _ = ctx.events.send(Event::FanTelemetry {
        device: ctx.info.id.clone(),
        channels: channels_out,
    });
    Ok(())
}

/// Per-screen frame delivery statistics, logged every [`SEND_STATS_WINDOW`] while frames flow.
#[derive(Default)]
struct SendStats {
    since: Option<Instant>,
    frames: u32,
    bytes: u64,
    total: Duration,
    max: Duration,
    h264_chunks: u32,
    bg_fps: u8,
    io: zerorgb_core::IoTiming,
}

const SEND_STATS_WINDOW: Duration = Duration::from_secs(10);

impl SendStats {
    fn add_io(&mut self, t: zerorgb_core::IoTiming) {
        self.io.write += t.write;
        self.io.read += t.read;
        self.io.flush += t.flush;
    }

    fn record_h264_chunk(&mut self, bg_fps: u8) {
        self.since.get_or_insert_with(Instant::now);
        self.h264_chunks += 1;
        self.bg_fps = bg_fps;
    }

    fn record(
        &mut self,
        screen: &str,
        device: &DeviceId,
        bytes: usize,
        took: Duration,
        dump_frames_dir: Option<&std::path::Path>,
    ) {
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        self.bytes += bytes as u64;
        self.total += took;
        self.max = self.max.max(took);
        let window = now.saturating_duration_since(since);
        if window >= SEND_STATS_WINDOW {
            if !crate::display::diagnostics_enabled_in(dump_frames_dir) {
                *self = Self::default();
                return;
            }
            tracing::info!(
                "{device}: display {screen}: {} frames in {:.1}s = {:.1} fps, send avg {:.1} ms max {:.1} ms, avg {} KiB (h264 chunks {}, bg_fps {}; per send: write {:.1} ms, reply {:.1} ms, flush {:.1} ms)",
                self.frames,
                window.as_secs_f64(),
                f64::from(self.frames) / window.as_secs_f64(),
                self.total.as_secs_f64() * 1000.0 / f64::from(self.frames),
                self.max.as_secs_f64() * 1000.0,
                self.bytes / u64::from(self.frames) / 1024,
                self.h264_chunks,
                self.bg_fps,
                self.io.write.as_secs_f64() * 1000.0 / f64::from(self.frames),
                self.io.read.as_secs_f64() * 1000.0 / f64::from(self.frames),
                self.io.flush.as_secs_f64() * 1000.0 / f64::from(self.frames),
            );
            *self = Self::default();
        }
    }
}
