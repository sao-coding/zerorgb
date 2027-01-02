//! Driver contract. Every device is driven through a [`DeviceDriver`]; in v0.1 all drivers
//! are produced by the plugin host (Luau plugins). The core ships **no vendor drivers**.

use crate::transport::{TransportHandle, TransportInfo};
use crate::{DeviceInfo, Result, Rgb};
use std::collections::HashMap;

/// One rendered lighting frame for a device: zone id -> per-LED colors
/// (length == zone.led_count). Only zones that changed need to be present.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightingFrame {
    pub zones: HashMap<String, Vec<Rgb>>,
}

/// One full period of a software effect, pre-rendered for devices that loop animations
/// themselves. `frames[i]` has `led_count` colors; frame `i` shows for `interval_ms`.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopAnimation {
    pub frames: Vec<Vec<Rgb>>,
    pub interval_ms: u32,
}

/// Shared per-LED colour cache: `zone_id -> colours`.
pub type DirectCache = std::sync::Arc<std::sync::RwLock<HashMap<String, Vec<Rgb>>>>;

/// State of [`DeviceDriver::start_fan_calibration`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FanCalibration {
    Running {
        /// Channel being measured.
        channel: Option<String>,
        done: usize,
        total: usize,
    },
    Finished,
    /// Ended early, with the reason.
    Aborted(String),
}

/// A live, initialized device. Methods are called from a single runtime worker thread per
/// device, so implementations may block briefly (USB IO) but must not block for long.
pub trait DeviceDriver: Send {
    fn info(&self) -> &DeviceInfo;

    /// Push one frame. Called at most `info().max_fps` times per second.
    fn render(&mut self, frame: &LightingFrame) -> Result<()>;

    /// Offered every time a zone's effective mode changes, before any software rendering.
    /// Return `Ok(true)` if the device now runs `mode` by itself (the runtime then stops
    /// streaming frames to this zone), `Ok(false)` to let the runtime render it in software.
    /// Modes whose effect id starts with `"hw:"` must return `Ok(true)` or an error.
    /// Drivers may also accept `Off` / `Static` here to avoid streaming entirely.
    fn apply_hardware_mode(
        &mut self,
        _zone: &str,
        _mode: &crate::lighting::LightingMode,
    ) -> Result<bool> {
        Ok(false)
    }

    /// Upload a looping animation to a zone whose `ZoneInfo::animation_upload` is set. Called by
    /// the runtime when such a zone gets a software effect (after `apply_hardware_mode`
    /// returned `Ok(false)`); the device then plays it without further host traffic.
    /// `anim` already respects the zone's limits.
    fn upload_animation(&mut self, _zone: &str, _anim: &LoopAnimation) -> Result<()> {
        Err(crate::Error::Unsupported("animation upload".into()))
    }

    /// Called once by the runtime after a pass that offered modes / animations to one or more
    /// zones (`apply_hardware_mode`, `upload_animation`). Drivers that defer slow device traffic
    /// (e.g. one radio upload per zone group instead of one per zone) send it here.
    /// Default: nothing to flush.
    fn flush_lighting(&mut self) -> Result<()> {
        Ok(())
    }

    /// Set a fan/pump channel duty in percent (already clamped & safety-checked by the engine).
    fn set_fan_percent(&mut self, _channel: &str, _percent: u8) -> Result<()> {
        Err(crate::Error::Unsupported("fan control".into()))
    }

    /// Stop controlling a channel: its policy went back to the hardware after we had set a duty.
    /// Default: nothing, the channel keeps its last duty until the device decides otherwise.
    fn release_fan(&mut self, _channel: &str) -> Result<()> {
        Ok(())
    }

    /// Read RPM for channels that report it: channel id -> rpm.
    fn read_fan_rpm(&mut self) -> Result<HashMap<String, u32>> {
        Ok(HashMap::new())
    }

    /// Start measuring the fan channels: which tachometer is theirs and how slow they can turn.
    /// The driver advances it from [`Self::read_fan_rpm`] and ignores the policies meanwhile.
    fn start_fan_calibration(&mut self) -> Result<()> {
        Err(crate::Error::Unsupported("fan calibration".into()))
    }

    /// Stop a running measurement and hand the channels back to their policies.
    fn stop_fan_calibration(&mut self, _reason: &str) {}

    /// The running measurement. When it ends, that is reported once.
    fn fan_calibration(&mut self) -> Option<FanCalibration> {
        None
    }

    /// Read device sensors: sensor id -> value (unit per `SensorInfo`).
    fn read_sensors(&mut self) -> Result<HashMap<String, f32>> {
        Ok(HashMap::new())
    }

    /// Show one encoded frame on a screen. `image` already matches the display's size and
    /// format (the runtime resizes, rotates and encodes). Called at most `max_fps` per second.
    fn display_frame(
        &mut self,
        _display: &str,
        _image: &crate::display::EncodedImage,
    ) -> Result<()> {
        Err(crate::Error::Unsupported("displays".into()))
    }

    /// Push a static background frame for hardware two-layer compositing.
    fn display_background_frame(
        &mut self,
        _display: &str,
        _image: &crate::display::EncodedImage,
    ) -> Result<()> {
        Err(crate::Error::Unsupported("display layers".into()))
    }

    /// Cumulative USB time spent in endpoint writes, reply reads and post-reply flush reads
    /// since the last call (the counters restart). `None` when the driver does not track it.
    fn take_io_timing(&mut self) -> Option<IoTiming> {
        None
    }

    /// Push a full-frame transparent PNG overlay (`width x height` in native orientation).
    fn display_overlay_png(&mut self, _display: &str, _png: &[u8]) -> Result<()> {
        Err(crate::Error::Unsupported("display layers".into()))
    }

    /// Start H.264 background streaming on a two-layer display at `fps`.
    fn start_display_h264(&mut self, _display: &str, _fps: u8) -> Result<()> {
        Err(crate::Error::Unsupported("display h264".into()))
    }

    /// Push one H.264 Annex-B chunk, returning `Ok(true)` if the device is ready to accept the
    /// next chunk immediately or `Ok(false)` if the runtime should wait and poll before pushing
    /// more.
    fn push_display_h264_chunk(
        &mut self,
        _display: &str,
        _chunk: &[u8],
        _is_last: bool,
    ) -> Result<bool> {
        Err(crate::Error::Unsupported("display h264".into()))
    }

    /// Poll whether the display's H.264 buffer is ready to accept another chunk (`Ok(true)` =
    /// ready, `Ok(false)` = still busy).
    fn query_display_h264_buffer(&mut self, _display: &str) -> Result<bool> {
        Err(crate::Error::Unsupported("display h264".into()))
    }

    /// Stop H.264 background playback and clear any active overlay.
    fn stop_display_h264(&mut self, _display: &str) -> Result<()> {
        Ok(())
    }

    /// Called when a display stops streaming (e.g. switched to Off or None) so drivers with
    /// per-frame allocations (such as a script VM) can reclaim dead buffers immediately.
    fn display_idle(&mut self, _display: &str) {}

    /// Screen backlight, 0..=100. Only called when `DisplayInfo::has_brightness`.
    fn set_display_brightness(&mut self, _display: &str, _percent: u8) -> Result<()> {
        Err(crate::Error::Unsupported("display brightness".into()))
    }

    /// Housekeeping, called about once a second while the device is open (also when nothing
    /// changed). For work the host would not re-trigger by itself: retrying a write that failed
    /// because the device was unreachable, noticing that it woke up. Keep it cheap when idle.
    fn tick(&mut self) -> Result<()> {
        Ok(())
    }

    /// Read back the colours the device currently shows in a zone (one per LED), to seed a
    /// per-LED editor. `Ok(None)` = the device cannot say. Must not change what the device shows.
    fn read_direct(&mut self, _zone: &str) -> Result<Option<Vec<crate::Rgb>>> {
        Ok(None)
    }

    /// Thread-safe handle to cached per-LED colours (`zone_id -> colours`).
    /// When provided, the runtime can answer `read_direct` immediately while the worker thread is
    /// busy writing to the device.
    fn direct_cache(&self) -> Option<DirectCache> {
        None
    }

    /// Put the device into a sane standalone state (hardware effect / safe fan speed).
    /// Called on app exit, before sleep, and before the driver is dropped.
    fn shutdown(&mut self) {}
}

/// Role name of the endpoint that triggered a claim. Companion endpoints use plugin-chosen roles.
pub const PRIMARY_ROLE: &str = "main";

/// One endpoint the runtime must open for a driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEndpoint {
    /// [`PRIMARY_ROLE`] for the first entry, plugin-defined (e.g. `"rx"`) for companions.
    pub role: String,
    pub info: TransportInfo,
    /// Interface to claim for USB endpoints (ignored otherwise).
    pub usb_interface: u8,
    /// 7-bit slave address to bind for I2C endpoints (ignored otherwise).
    pub i2c_address: u8,
    /// Line settings to open serial endpoints with (ignored otherwise).
    pub serial: crate::transport::SerialSettings,
}

/// Everything a driver needs opened. `endpoints[0]` is always the primary.
/// All endpoints are claimed together and released together when the driver goes away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimPlan {
    pub endpoints: Vec<PlannedEndpoint>,
}

/// An opened endpoint, in the same order as the [`ClaimPlan`].
#[derive(Debug)]
pub struct OpenedEndpoint {
    pub role: String,
    pub info: TransportInfo,
    pub handle: TransportHandle,
}

/// Something that can claim endpoints (HID interfaces / USB devices) and produce drivers
/// (one factory per plugin).
/// Time a driver spent in USB endpoint I/O, split by phase.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IoTiming {
    pub write: std::time::Duration,
    pub read: std::time::Duration,
    pub flush: std::time::Duration,
}

pub trait DriverFactory: Send + Sync {
    /// Plugin id, e.g. "example.virtual-strip".
    fn id(&self) -> &str;

    /// Does this factory want `primary` as the main endpoint of a new driver?
    /// Must be cheap and side-effect free.
    fn matches(&self, primary: &TransportInfo) -> bool;

    /// Decide what to open for a matching `primary`. `unclaimed` lists every endpoint currently
    /// not owned by any driver (it includes `primary`). Return `None` when a required companion
    /// is missing; the runtime retries on the next rescan. Must be side-effect free.
    fn plan(&self, primary: &TransportInfo, unclaimed: &[TransportInfo]) -> Option<ClaimPlan>;

    /// Device id the driver created from this plan will have (`"<plugin>/<serial or path>"`),
    /// so the runtime can look up persisted settings before `create`.
    fn device_id(&self, plan: &ClaimPlan) -> crate::DeviceId;

    /// Substrings (matched case-insensitively) of device ids this plan's device used to have
    /// before it got a stable id (see `device_id`). The runtime copies the best matching saved
    /// state to the new id when the new id has none. Default: none.
    fn legacy_id_patterns(&self, _plan: &ClaimPlan) -> Vec<String> {
        Vec::new()
    }

    /// Initialize a driver from opened endpoints (same order as the plan). `settings` are the
    /// user's persisted values for this device (possibly empty; drivers apply defaults).
    fn create(
        &self,
        endpoints: Vec<OpenedEndpoint>,
        settings: &crate::settings::DeviceSettings,
    ) -> Result<Box<dyn DeviceDriver>>;
}
