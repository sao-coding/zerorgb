//! Service orchestrator owning profiles, auto-profile switching, power management,
//! debounced config persistence, and the `AppEvent` broadcast loop.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch, Notify};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::{DisplayMode, FitMode};
use zerorgb_core::{AppPaths, Rgb};
use zerorgb_runtime::Runtime;

use crate::auto_profile::{AutoProfileContext, AutoProfileManager};
use crate::capabilities::PlatformCapabilities;
use crate::error::{internal_key, invalid_key, not_found_key, Result};
use crate::events::AppEvent;
use crate::i18n::{self, Catalog, PluginDir};
use crate::power::PowerManager;
use crate::profiles::apply::{self, EventSyncOutcome};
use crate::profiles::capture;
use crate::profiles::types::{AutoProfileRule, Onboarding, ProfileMeta};
use crate::profiles::{self, affected_devices, ProfileStore};
use crate::watchers::{DisplayPowerWatcher, ForegroundWatcher};

/// Wire shape of the app preferences stored in `config.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub version: u32,
    pub saved_colors: Vec<String>,
    pub recent_colors: Vec<String>,
}

/// Wire shape of the onboarding state returned to the UI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingView {
    #[serde(flatten)]
    pub state: Onboarding,
    /// The guide is never opened on its own after a minimized start.
    pub minimized: bool,
}

/// Auto-profile rules and display-off lighting configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoProfileConfig {
    pub rules: Vec<AutoProfileRule>,
    pub off_on_display_sleep: bool,
}

/// Parameters for rendering a display preview image.
#[derive(Debug, Clone)]
pub struct DisplayPreviewRequest {
    pub device: String,
    pub display: String,
    pub path: String,
    pub fit: FitMode,
    pub rotation: u16,
    pub mode: Option<DisplayMode>,
    pub max_edge: Option<u32>,
}

const EVENT_CHANNEL_CAPACITY: usize = 256;
const AUTOSAVE_DEBOUNCE: Duration = Duration::from_millis(500);

struct ApplyGuard<'a>(&'a AtomicUsize);

impl Drop for ApplyGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Coordinates [`ProfileStore`], [`AutoProfileManager`], [`PowerManager`], and runtime event
/// synchronization without any GUI or Tauri dependency.
pub struct ProfileService {
    paths: AppPaths,
    runtime: Option<Arc<Runtime>>,
    startup_error: Option<String>,
    profiles: Arc<ProfileStore>,
    auto_profile: Arc<AutoProfileManager>,
    power: Option<Arc<PowerManager>>,
    apply_depth: Arc<AtomicUsize>,
    events: broadcast::Sender<AppEvent>,
    display_power_watcher: Arc<dyn DisplayPowerWatcher>,
    base_capabilities: PlatformCapabilities,
    shutdown_tx: watch::Sender<bool>,
}

impl ProfileService {
    /// Start the service and spawn background event + debounced autosave tasks.
    ///
    /// Must be called inside a Tokio runtime.
    pub fn start(
        paths: AppPaths,
        runtime: Option<Arc<Runtime>>,
        startup_error: Option<String>,
        profiles: Arc<ProfileStore>,
        foreground_watcher: Arc<dyn ForegroundWatcher>,
        display_power_watcher: Arc<dyn DisplayPowerWatcher>,
        base_capabilities: PlatformCapabilities,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let apply_depth = Arc::new(AtomicUsize::new(0));
        let auto_profile = AutoProfileManager::new(foreground_watcher);
        let (auto_rules, off_on_display_sleep) = profiles.auto_profile_config();

        let power = runtime.as_ref().map(|rt| {
            let p = PowerManager::start(
                Arc::clone(rt),
                Arc::clone(&display_power_watcher),
                off_on_display_sleep,
            );

            auto_profile.attach(AutoProfileContext {
                runtime: Arc::clone(rt),
                profiles: Arc::clone(&profiles),
                apply_depth: Arc::clone(&apply_depth),
                paths: paths.clone(),
                events: events.clone(),
                tokio_handle: tokio::runtime::Handle::current(),
            });

            // Debounced (500 ms trailing) auto-save writer for config.json.
            let autosave_notify = Arc::new(Notify::new());
            {
                let profiles_ref = Arc::clone(&profiles);
                let notify = Arc::clone(&autosave_notify);
                let mut stop_rx = shutdown_rx.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            () = notify.notified() => {}
                            _ = stop_rx.changed() => {
                                if *stop_rx.borrow() {
                                    break;
                                }
                            }
                        }
                        loop {
                            tokio::select! {
                                () = tokio::time::sleep(AUTOSAVE_DEBOUNCE) => break,
                                () = notify.notified() => {}
                                _ = stop_rx.changed() => {
                                    if *stop_rx.borrow() {
                                        let _ = profiles_ref.flush();
                                        return;
                                    }
                                }
                            }
                        }
                        if let Err(e) = profiles_ref.flush() {
                            tracing::warn!("profile auto-save failed: {}", e.message);
                        }
                    }
                });
            }

            // Forward runtime events and keep profiles in sync.
            {
                let rt_ref = Arc::clone(rt);
                let profiles_ref = Arc::clone(&profiles);
                let auto_ref = Arc::clone(&auto_profile);
                let depth_ref = Arc::clone(&apply_depth);
                let paths_ref = paths.clone();
                let events_tx = events.clone();
                let mut stop_rx = shutdown_rx;
                let mut rx = rt.subscribe();
                tokio::spawn(async move {
                    use tokio::sync::broadcast::error::RecvError;
                    loop {
                        tokio::select! {
                            res = rx.recv() => match res {
                                Ok(ev) => {
                                    let (outcome, emit_dev) = apply::handle_runtime_event(
                                        &rt_ref,
                                        &profiles_ref,
                                        &auto_ref,
                                        &depth_ref,
                                        &paths_ref,
                                        &ev,
                                    );
                                    if let Some(dev_id) = emit_dev {
                                        profiles::emit_device_states(
                                            &events_tx,
                                            &rt_ref,
                                            std::slice::from_ref(&dev_id),
                                        );
                                    }
                                    if let EventSyncOutcome::ProfilesChanged { schedule_autosave } =
                                        outcome
                                    {
                                        if schedule_autosave {
                                            autosave_notify.notify_one();
                                        }
                                        let _ = events_tx.send(AppEvent::ProfilesChanged(
                                            profiles_ref.changed_payload(),
                                        ));
                                    }
                                    let _ = events_tx.send(AppEvent::Runtime(Box::new(ev)));
                                }
                                Err(RecvError::Lagged(_)) => {}
                                Err(RecvError::Closed) => break,
                            },
                            _ = stop_rx.changed() => {
                                if *stop_rx.borrow() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }

            auto_profile.sync_rules(auto_rules);
            p
        });

        Arc::new(Self {
            paths,
            runtime,
            startup_error,
            profiles,
            auto_profile,
            power,
            apply_depth,
            events,
            display_power_watcher,
            base_capabilities,
            shutdown_tx,
        })
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn profiles(&self) -> &Arc<ProfileStore> {
        &self.profiles
    }

    pub fn auto_profile(&self) -> &Arc<AutoProfileManager> {
        &self.auto_profile
    }

    pub fn power(&self) -> Option<&Arc<PowerManager>> {
        self.power.as_ref()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<AppEvent> {
        self.events.subscribe()
    }

    pub fn event_sender(&self) -> &broadcast::Sender<AppEvent> {
        &self.events
    }

    pub fn emit(&self, ev: AppEvent) {
        let _ = self.events.send(ev);
    }

    pub fn emit_profiles_changed(&self) {
        self.emit(AppEvent::ProfilesChanged(self.profiles.changed_payload()));
    }

    pub fn emit_device_states(&self, ids: &[DeviceId]) {
        if let Some(rt) = &self.runtime {
            profiles::emit_device_states(&self.events, rt, ids);
        }
    }

    pub fn platform_capabilities(&self) -> PlatformCapabilities {
        let mut caps = self.base_capabilities;
        caps.display_power_watch = self.display_power_watcher.is_available();
        caps
    }

    fn require_runtime(&self) -> Result<&Arc<Runtime>> {
        self.runtime.as_ref().ok_or_else(|| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.runtime.unavailable",
                self.startup_error
                    .clone()
                    .unwrap_or_else(|| "runtime not running".into()),
            )
        })
    }

    pub fn profile_list(&self) -> Vec<ProfileMeta> {
        self.profiles.list()
    }

    pub fn profile_active(&self) -> Option<String> {
        self.profiles.active()
    }

    pub fn profile_save(&self, name: String, id: Option<String>) -> Result<ProfileMeta> {
        let rt = self.require_runtime()?;
        let devices = capture::capture(rt)?;
        let meta = self.profiles.save(name, id, devices)?;
        self.emit_profiles_changed();
        Ok(meta)
    }

    pub fn profile_apply(&self, id: &str) -> Result<()> {
        let profile = self.profiles.get(id)?;
        let rt = self.require_runtime()?;
        self.auto_profile.on_manual_profile_change();
        self.profiles.clear_seed_from_live();
        self.profiles.set_active(Some(id.to_owned()))?;
        self.apply_depth.fetch_add(1, Ordering::Acquire);
        let _guard = ApplyGuard(&self.apply_depth);
        let touched = apply::apply(rt, &profile, &self.paths);
        profiles::emit_device_states(&self.events, rt, &touched);
        self.emit_profiles_changed();
        Ok(())
    }

    pub fn profile_rename(&self, id: &str, name: String) -> Result<ProfileMeta> {
        let meta = self.profiles.rename(id, name)?;
        self.emit_profiles_changed();
        Ok(meta)
    }

    pub fn profile_delete(&self, id: &str) -> Result<()> {
        self.profiles.delete(id)?;
        let (rules, _) = self.profiles.auto_profile_config();
        self.auto_profile.sync_rules(rules);
        self.emit_profiles_changed();
        Ok(())
    }

    pub fn profile_import_bytes(&self, bytes: &[u8]) -> Result<ProfileMeta> {
        let meta = self.profiles.import_profile_bytes(bytes)?;
        self.emit_profiles_changed();
        Ok(meta)
    }

    pub fn profile_import(&self, path: &Path) -> Result<ProfileMeta> {
        let meta = self.profiles.import_profile(path)?;
        self.emit_profiles_changed();
        Ok(meta)
    }

    pub fn profile_export_bytes(&self, id: &str) -> Result<Vec<u8>> {
        self.profiles.export_profile_bytes(id)
    }

    pub fn profile_export(&self, id: &str, path: &Path) -> Result<()> {
        self.profiles.export_profile(id, path)
    }

    pub fn config_import_bytes(&self, bytes: &[u8]) -> Result<()> {
        self.profiles.import_config_bytes(bytes)?;
        self.emit_profiles_changed();
        Ok(())
    }

    pub fn config_import(&self, path: &Path) -> Result<()> {
        self.profiles.import_config(path)?;
        self.emit_profiles_changed();
        Ok(())
    }

    pub fn config_export_bytes(&self) -> Result<Vec<u8>> {
        self.profiles.export_config_bytes()
    }

    pub fn config_export(&self, path: &Path) -> Result<()> {
        self.profiles.export_config(path)
    }

    pub fn get_app_settings(&self) -> AppSettings {
        let (saved_colors, recent_colors) = self.profiles.colors();
        AppSettings {
            version: 1,
            saved_colors,
            recent_colors,
        }
    }

    pub fn update_app_settings(&self, settings: AppSettings) -> Result<AppSettings> {
        self.profiles
            .set_colors(&settings.saved_colors, &settings.recent_colors)?;
        Ok(self.get_app_settings())
    }

    pub fn get_onboarding(&self, minimized: bool) -> OnboardingView {
        OnboardingView {
            state: self.profiles.onboarding(),
            minimized,
        }
    }

    pub fn set_onboarding(&self, onboarding: Onboarding) -> Result<()> {
        self.profiles.set_onboarding(onboarding)
    }

    pub fn get_auto_profile_config(&self) -> AutoProfileConfig {
        let (rules, off_on_display_sleep) = self.profiles.auto_profile_config();
        AutoProfileConfig {
            rules,
            off_on_display_sleep,
        }
    }

    pub fn set_auto_profile_config(&self, config: AutoProfileConfig) -> Result<AutoProfileConfig> {
        let (rules, off_on_display_sleep) = self
            .profiles
            .set_auto_profile_config(&config.rules, config.off_on_display_sleep)?;
        if self.runtime.is_some() {
            self.auto_profile.sync_rules(rules.clone());
            if let Some(power) = &self.power {
                power.set_display_off_enabled(off_on_display_sleep);
            }
        }
        Ok(AutoProfileConfig {
            rules,
            off_on_display_sleep,
        })
    }

    pub fn query(&self, q: Query) -> Result<Response> {
        self.require_runtime()?.query(q)
    }

    pub fn execute(&self, mut cmd: Command, origin: Origin) -> Result<()> {
        if let Command::SetDisplay { state, .. } = &mut cmd {
            crate::assets::resolve_mode_asset_paths(&self.paths, &mut state.mode);
        }
        let rt = self.require_runtime()?;
        let devices = affected_devices(&cmd);
        let res = rt.execute(cmd, origin);
        // The runtime emits `state_changed` on most successes, but not for no-op settings
        // changes and nothing on failure; re-emit the real snapshot so the UI never keeps a
        // stale view.
        self.emit_device_states(&devices);
        res
    }

    pub fn startup_error(&self) -> Option<String> {
        self.startup_error.clone()
    }

    pub fn read_zone_colors(&self, device: &str, zone: &str) -> Result<Option<Vec<Rgb>>> {
        let rt = self.require_runtime()?;
        let id = DeviceId(device.to_owned());
        rt.read_direct(&id, zone).map_err(|e| {
            internal_key("errors.device.readColorsFailed", e.to_string())
                .with_param("detail", e.to_string())
        })
    }

    pub fn display_preview(&self, req: DisplayPreviewRequest) -> Result<String> {
        let rt = self.require_runtime()?;
        let Response::Devices(devices) = rt.query(Query::Devices)? else {
            return Err(internal_key(
                "errors.runtime.unexpectedResponse",
                "unexpected response",
            ));
        };
        let info = devices
            .iter()
            .find(|d| d.info.id.as_str() == req.device)
            .and_then(|d| d.info.displays.iter().find(|x| x.id == req.display))
            .cloned()
            .ok_or_else(|| {
                not_found_key(
                    "errors.display.notFound",
                    format!("no such display: {}#{}", req.device, req.display),
                )
                .with_param("device", req.device.clone())
                .with_param("display", req.display.clone())
            })?;
        let mut mode = req.mode;
        if let Some(m) = mode.as_mut() {
            crate::assets::resolve_mode_asset_paths(&self.paths, m);
        }
        let media_path = crate::assets::resolve_asset_str(&self.paths, &req.path);
        let sensors = rt.sensors();
        let widgets_dir = rt.config().widgets_dir.as_deref();
        let png = (|| -> std::result::Result<Vec<u8>, String> {
            if let Some(mode) = mode.as_ref().filter(|m| {
                matches!(
                    m,
                    DisplayMode::Gauge { .. }
                        | DisplayMode::Panel { .. }
                        | DisplayMode::Canvas { .. }
                )
            }) {
                if let Some(png) = zerorgb_runtime::preview_live_png_in(
                    sensors,
                    &info,
                    mode,
                    req.rotation,
                    req.max_edge,
                    widgets_dir,
                )
                .map_err(|e| e.to_string())?
                {
                    return Ok(png);
                }
            }
            zerorgb_display::render_preview_png(
                &info,
                &media_path,
                req.fit,
                req.rotation,
                req.max_edge,
            )
            .map_err(|e| e.to_string())
        })()
        .map_err(|detail| {
            invalid_key("errors.display.renderFailed", detail.clone()).with_param("detail", detail)
        })?;
        Ok(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        ))
    }

    pub fn list_running_processes(&self) -> Vec<String> {
        self.auto_profile.list_processes()
    }

    pub fn i18n_catalog(&self) -> Catalog {
        let plugins: Vec<PluginDir> = match self
            .runtime
            .as_ref()
            .and_then(|rt| rt.query(Query::Plugins).ok())
        {
            Some(Response::Plugins(list)) => list
                .into_iter()
                .map(|p| PluginDir {
                    id: p.id,
                    dir: p.path.into(),
                })
                .collect(),
            _ => Vec::new(),
        };
        i18n::scan_catalog(Some(&self.paths.locales_dir), &plugins)
    }

    pub fn get_locale(&self) -> Option<String> {
        self.profiles.locale()
    }

    pub fn set_locale(&self, tag: &str) -> Result<()> {
        i18n::validate_tag(tag)?;
        self.profiles.set_locale(Some(tag.to_owned()))
    }

    /// Flush deferred config writes and stop background watchers/tasks.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.auto_profile.shutdown();
        if let Some(power) = &self.power {
            power.shutdown();
        }
        let _ = self.profiles.flush();
    }
}

impl zerorgb_http::ProfileProvider for ProfileService {
    fn list(&self) -> Vec<ProfileMeta> {
        self.profile_list()
    }

    fn active(&self) -> Option<String> {
        self.profile_active()
    }

    fn apply(&self, id: &str) -> Result<()> {
        self.profile_apply(id)
    }
}

impl zerorgb_openrgb::ProfileProvider for ProfileService {
    fn list(&self) -> Vec<zerorgb_openrgb::ProfileEntry> {
        self.profile_list()
            .into_iter()
            .map(|m| zerorgb_openrgb::ProfileEntry {
                id: m.id,
                name: m.name,
            })
            .collect()
    }

    fn apply(&self, id: &str) -> Result<()> {
        self.profile_apply(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecretStore;
    use crate::watchers::NoopForegroundWatcher;
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use zerorgb_api::{Command, ControlPlane, Event, Origin, Query, Response, Target};
    use zerorgb_core::device::{DeviceInfo, DeviceType, ZoneInfo, ZoneKind};
    use zerorgb_core::driver::{ClaimPlan, DeviceDriver, DriverFactory, OpenedEndpoint};
    use zerorgb_core::lighting::LightingMode;
    use zerorgb_core::settings::DeviceSettings;
    use zerorgb_core::transport::{HidBackend, HidDevice, HidDeviceInfo, TransportInfo};
    use zerorgb_core::{LightingFrame, PlannedEndpoint, Rgb, PRIMARY_ROLE};
    use zerorgb_runtime::RuntimeConfig;

    const DEV_ID: &str = "community.test/svc1";

    struct FakeHid(HidDeviceInfo);
    impl HidDevice for FakeHid {
        fn info(&self) -> &HidDeviceInfo {
            &self.0
        }
        fn write(&mut self, data: &[u8]) -> zerorgb_core::Result<usize> {
            Ok(data.len())
        }
        fn send_feature_report(&mut self, _data: &[u8]) -> zerorgb_core::Result<()> {
            Ok(())
        }
        fn get_feature_report(&mut self, _buf: &mut [u8]) -> zerorgb_core::Result<usize> {
            Ok(0)
        }
        fn read_timeout(
            &mut self,
            _buf: &mut [u8],
            _timeout_ms: i32,
        ) -> zerorgb_core::Result<usize> {
            Ok(0)
        }
    }

    struct FakeBackend(Vec<HidDeviceInfo>);
    impl HidBackend for FakeBackend {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn enumerate(&self) -> zerorgb_core::Result<Vec<HidDeviceInfo>> {
            Ok(self.0.clone())
        }
        fn open(&self, info: &HidDeviceInfo) -> zerorgb_core::Result<Box<dyn HidDevice>> {
            Ok(Box::new(FakeHid(info.clone())))
        }
    }

    struct FakeDriver(DeviceInfo);
    impl DeviceDriver for FakeDriver {
        fn info(&self) -> &DeviceInfo {
            &self.0
        }
        fn render(&mut self, _frame: &LightingFrame) -> zerorgb_core::Result<()> {
            Ok(())
        }
    }

    struct FakeFactory;
    impl DriverFactory for FakeFactory {
        fn id(&self) -> &'static str {
            "community.test"
        }
        fn matches(&self, primary: &TransportInfo) -> bool {
            matches!(primary, TransportInfo::Hid(d) if d.vendor_id == 0x1234)
        }
        fn plan(&self, primary: &TransportInfo, _unclaimed: &[TransportInfo]) -> Option<ClaimPlan> {
            Some(ClaimPlan {
                endpoints: vec![PlannedEndpoint {
                    role: PRIMARY_ROLE.into(),
                    info: primary.clone(),
                    usb_interface: 0,
                    i2c_address: 0,
                    serial: Default::default(),
                }],
            })
        }
        fn device_id(&self, _plan: &ClaimPlan) -> DeviceId {
            DeviceId(DEV_ID.into())
        }
        fn create(
            &self,
            _endpoints: Vec<OpenedEndpoint>,
            _settings: &DeviceSettings,
        ) -> zerorgb_core::Result<Box<dyn DeviceDriver>> {
            Ok(Box::new(FakeDriver(DeviceInfo {
                id: DeviceId(DEV_ID.into()),
                plugin_id: "community.test".into(),
                name: "Test".into(),
                vendor: "Test".into(),
                device_type: Some(DeviceType::LedStrip),
                max_fps: 30,
                zones: vec![ZoneInfo {
                    id: "z0".into(),
                    name: "Z0".into(),
                    led_count: 10,
                    kind: ZoneKind::Linear,
                    hardware_effects: vec![],
                    animation_upload: None,
                    realtime_whole: false,
                    led_info: vec![],
                    group: None,
                    positions: None,
                }],
                fans: vec![],
                displays: vec![],
                sensors: vec![],
                settings: vec![],
            })))
        }
    }

    fn start_rt(paths: &AppPaths) -> Arc<Runtime> {
        let cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path: paths.state_file(),
            enable_hidapi: false,
            enable_usb: false,
            enable_gpu_i2c: false,
            enable_smbus_ram: false,
            enable_serial: false,
            enable_virtual_demo: false,
            ..Default::default()
        };
        let dev = HidDeviceInfo {
            path: "hid://test".into(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page: 0,
            usage: 0,
            interface_number: 0,
            serial_number: Some("1".into()),
            manufacturer: None,
            product: None,
        };
        let rt = Runtime::start_with(
            cfg,
            vec![Arc::new(FakeBackend(vec![dev]))],
            vec![],
            vec![Arc::new(FakeFactory)],
            vec![],
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Response::Devices(devs)) = rt.query(Query::Devices) {
                if !devs.is_empty() {
                    return rt;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("device did not appear");
    }

    type DisplayCallback = Arc<dyn Fn(bool) + Send + Sync>;

    struct FixedDisplayWatcher {
        available: bool,
        callback: Mutex<Option<DisplayCallback>>,
    }
    impl DisplayPowerWatcher for FixedDisplayWatcher {
        fn is_available(&self) -> bool {
            self.available
        }
        fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>) {
            let mut g = self.callback.lock().unwrap();
            *g = if enabled { Some(on_change) } else { None };
        }
    }

    #[tokio::test]
    async fn service_emits_app_events_autosaves_and_reports_display_capability() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let rt = start_rt(&paths);
        let secrets = Arc::new(MemorySecretStore::new());
        let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
        let disp_watcher = Arc::new(FixedDisplayWatcher {
            available: false,
            callback: Mutex::new(None),
        });

        let svc = ProfileService::start(
            paths.clone(),
            Some(Arc::clone(&rt)),
            None,
            Arc::clone(&profiles),
            Arc::new(NoopForegroundWatcher),
            Arc::clone(&disp_watcher) as Arc<dyn DisplayPowerWatcher>,
            PlatformCapabilities::default(),
        );
        assert!(!svc.platform_capabilities().display_power_watch);

        let mut rx = svc.subscribe_events();
        let meta = svc.profile_save("Night".into(), None).unwrap();
        assert_eq!(svc.profile_active().as_deref(), Some(meta.id.as_str()));

        let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(ev, AppEvent::ProfilesChanged(p) if p.active == Some(meta.id.clone())));

        // Changing lighting triggers runtime event loop -> AppEvent::ProfilesChanged + AppEvent::Runtime
        // and debounced autosave into Night.
        let red = LightingMode::Static {
            color: Rgb::new(255, 0, 0),
        };
        rt.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(DEV_ID.into()),
                    zone: "z0".into(),
                },
                mode: red.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();

        let mut saw_runtime = false;
        let mut saw_profiles = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline && (!saw_runtime || !saw_profiles) {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
                match ev {
                    AppEvent::Runtime(inner) if matches!(*inner, Event::StateChanged(_)) => {
                        saw_runtime = true;
                    }
                    AppEvent::ProfilesChanged(_) => {
                        saw_profiles = true;
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_runtime && saw_profiles);

        // Shutdown flushes immediately even before 500 ms debounce elapses.
        svc.shutdown();
        let reloaded = ProfileStore::from_paths(&paths, Arc::new(MemorySecretStore::new()));
        let saved = reloaded.get(&meta.id).unwrap();
        let mut expected = BTreeMap::new();
        expected.insert("z0".to_owned(), red);
        assert_eq!(saved.devices[0].lighting, expected);
        rt.shutdown();
    }

    #[tokio::test]
    async fn service_manages_i18n_catalog_and_locale() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        std::fs::create_dir_all(&paths.locales_dir).unwrap();
        std::fs::write(
            paths.locales_dir.join("fr.json"),
            r#"{"_meta":{"name":"Français"},"app":{"hello":"bonjour"}}"#,
        )
        .unwrap();
        let secrets = Arc::new(MemorySecretStore::new());
        let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
        let svc = ProfileService::start(
            paths,
            None,
            None,
            profiles,
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            PlatformCapabilities::default(),
        );

        let cat = svc.i18n_catalog();
        assert_eq!(cat.app_user.len(), 1);
        assert_eq!(cat.languages.len(), 1);
        assert_eq!(cat.languages[0].tag, "fr");
        assert_eq!(svc.get_locale(), None);

        let err = svc.set_locale("../bad").unwrap_err();
        assert_eq!(err.key.as_deref(), Some("errors.settings.invalidLanguage"));
        assert_eq!(svc.get_locale(), None);

        svc.set_locale("zh-TW").unwrap();
        assert_eq!(svc.get_locale().as_deref(), Some("zh-TW"));
        svc.shutdown();
    }

    #[tokio::test]
    async fn service_manages_settings_onboarding_auto_profile_and_runtime_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let rt = start_rt(&paths);
        let secrets = Arc::new(MemorySecretStore::new());
        let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
        let svc = ProfileService::start(
            paths,
            Some(Arc::clone(&rt)),
            None,
            profiles,
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            PlatformCapabilities::default(),
        );

        let updated = svc
            .update_app_settings(AppSettings {
                version: 1,
                saved_colors: vec!["#112233".into(), "invalid".into()],
                recent_colors: vec!["#445566".into()],
            })
            .unwrap();
        assert_eq!(updated.saved_colors, vec!["#112233"]);
        assert_eq!(updated.recent_colors, vec!["#445566"]);
        assert_eq!(svc.get_app_settings(), updated);

        assert!(!svc.get_onboarding(true).state.completed);
        assert!(svc.get_onboarding(true).minimized);
        svc.set_onboarding(Onboarding {
            completed: true,
            step: crate::profiles::OnboardingStep::Finish,
        })
        .unwrap();
        assert!(svc.get_onboarding(false).state.completed);

        let ap = svc
            .set_auto_profile_config(AutoProfileConfig {
                rules: vec![AutoProfileRule {
                    exe: "game.exe".into(),
                    profile_id: "default".into(),
                }],
                off_on_display_sleep: true,
            })
            .unwrap();
        assert_eq!(svc.get_auto_profile_config(), ap);

        assert!(svc.startup_error().is_none());
        let Response::Devices(devs) = svc.query(Query::Devices).unwrap() else {
            panic!("expected devices response");
        };
        assert_eq!(devs.len(), 1);
        assert!(svc.read_zone_colors(DEV_ID, "z0").unwrap().is_none());

        let missing_display = svc
            .display_preview(DisplayPreviewRequest {
                device: DEV_ID.into(),
                display: "missing".into(),
                path: String::new(),
                fit: FitMode::Cover,
                rotation: 0,
                mode: None,
                max_edge: None,
            })
            .unwrap_err();
        assert_eq!(missing_display.code, ErrorCode::NotFound);
        assert_eq!(
            missing_display.key.as_deref(),
            Some("errors.display.notFound")
        );

        svc.shutdown();
        rt.shutdown();
    }
}
