//! Service orchestrator owning profiles, auto-profile switching, power management,
//! debounced config persistence, and the `AppEvent` broadcast loop.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;
use tokio::sync::{broadcast, watch, Notify};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::{CanvasLayer, DisplayMode, FitMode};
use zerorgb_core::{AppPaths, Rgb};
use zerorgb_html::{Diagnostic, ImportedDesign, TemplateContext, WidgetManifest};
use zerorgb_runtime::{HtmlEngineStatus, Runtime};
use zerorgb_store::{
    IndexView, InstallDesignOutcome, InstalledRecord, InstalledView, Recommendation, Store,
    StoreSettings, UpdateInfo,
};

use crate::auto_profile::{AutoProfileContext, AutoProfileManager};
use crate::canvases::{
    self, ImportedPackageSummary, LocalDesignSummary, PreviewThumbnailRequest, SavedCanvasDesign,
    SavedCanvasSummary,
};
use crate::capabilities::PlatformCapabilities;
use crate::error::{internal_key, invalid_key, not_found_key, Result};
use crate::events::{AppEvent, DaemonStatusPayload, StoreSummaryPayload};
use crate::html_widgets::{
    self, HtmlPreviewRequest, HtmlPreviewResult, HtmlWidgetSource, HtmlWidgetSummary,
};
use crate::http_api::{self, HttpApiInfo, HttpConfig, HttpControl, HttpStatus};
use crate::i18n::{self, Catalog, PluginDir};
use crate::mqtt::{
    self, BrokerStatus, DiscoveredMqttLight, MqttConfig, MqttManagerHandle, MqttStatus,
};
use crate::openrgb::{self, OpenRgbConfig, OpenRgbInfo, OpenRgbServerHandle, OpenRgbStatus};
use crate::power::PowerManager;
use crate::profiles::apply::{self, EventSyncOutcome};
use crate::profiles::capture;
use crate::profiles::types::{AutoProfileRule, Onboarding, ProfileMeta};
use crate::profiles::{self, affected_devices, ProfileStore};
use crate::store::StoreSettingsView;
use crate::watchers::{
    DisplayPowerWatcher, ForegroundHelper, ForegroundWatcher, SessionLockWatcher,
};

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

/// Auto-profile rules and power-off lighting/display configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoProfileConfig {
    pub rules: Vec<AutoProfileRule>,
    pub off_on_display_sleep: bool,
    pub off_on_lock: bool,
}

/// Daemon elevation state and persisted `run_as_admin` preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonElevationStatus {
    pub is_elevated: bool,
    pub run_as_admin: bool,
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
const STARTUP_STORE_CHECK_DELAY: Duration = Duration::from_secs(8);

struct ApplyGuard<'a>(&'a AtomicUsize);

impl Drop for ApplyGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Host startup options for [`ProfileService::start_with_options`].
#[derive(Debug, Clone)]
pub struct ServiceOptions {
    pub app_version: String,
    pub supported_api: String,
    pub exe_plugins_dir: Option<PathBuf>,
    pub broker_executable: Option<PathBuf>,
    pub start_http: bool,
    pub check_store_on_startup: bool,
    pub startup_store_check_delay: Duration,
}

impl Default for ServiceOptions {
    fn default() -> Self {
        Self {
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            supported_api: zerorgb_plugin_host::HOST_API_VERSION.to_owned(),
            exe_plugins_dir: None,
            broker_executable: None,
            start_http: true,
            check_store_on_startup: true,
            startup_store_check_delay: STARTUP_STORE_CHECK_DELAY,
        }
    }
}

/// Alias used by transport-independent RPC dispatch.
pub type AppService = ProfileService;

enum RuntimeSlot {
    Starting,
    Ready(Arc<Runtime>),
    Failed(Option<String>),
}

enum RuntimeInit {
    Starting,
    Ready(Arc<Runtime>),
    Failed(Option<String>),
}

/// Coordinates [`ProfileStore`], [`Store`], [`AutoProfileManager`], [`PowerManager`], network
/// services (MQTT, OpenRGB SDK server, HTTP API control), and runtime event synchronization
/// without any GUI or Tauri dependency.
pub struct ProfileService {
    paths: AppPaths,
    runtime: RwLock<RuntimeSlot>,
    options: ServiceOptions,
    profiles: Arc<ProfileStore>,
    store: Arc<Store>,
    store_summary: Mutex<Option<StoreSummaryPayload>>,
    tray_locale_tx: watch::Sender<Option<String>>,
    auto_profile: Arc<AutoProfileManager>,
    power: OnceLock<Arc<PowerManager>>,
    mqtt: OnceLock<MqttManagerHandle>,
    openrgb: OnceLock<OpenRgbServerHandle>,
    http: RwLock<Option<Arc<dyn HttpControl>>>,
    apply_depth: Arc<AtomicUsize>,
    events: broadcast::Sender<AppEvent>,
    runtime_events: broadcast::Sender<zerorgb_api::Event>,
    display_power_watcher: Arc<dyn DisplayPowerWatcher>,
    session_lock_watcher: Arc<dyn SessionLockWatcher>,
    base_capabilities: PlatformCapabilities,
    shutdown_tx: watch::Sender<bool>,
    shutdown_requested: Arc<AtomicBool>,
    shutdown_started: AtomicBool,
    end_session_tx: watch::Sender<bool>,
    end_session_guard: Mutex<Option<crate::platform::EndSessionGuard>>,
}

impl ProfileService {
    /// Start the service with default [`ServiceOptions`] and spawn background tasks.
    ///
    /// Must be called inside a Tokio runtime.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        paths: AppPaths,
        runtime: Option<Arc<Runtime>>,
        startup_error: Option<String>,
        profiles: Arc<ProfileStore>,
        foreground_watcher: Arc<dyn ForegroundWatcher>,
        display_power_watcher: Arc<dyn DisplayPowerWatcher>,
        session_lock_watcher: Arc<dyn SessionLockWatcher>,
        base_capabilities: PlatformCapabilities,
    ) -> Arc<Self> {
        Self::start_with_options(
            paths,
            runtime,
            startup_error,
            profiles,
            foreground_watcher,
            display_power_watcher,
            session_lock_watcher,
            base_capabilities,
            ServiceOptions::default(),
        )
    }

    /// Start the service with explicit [`ServiceOptions`] and spawn background event, autosave,
    /// MQTT, OpenRGB, and (optionally) HTTP server tasks.
    ///
    /// Must be called inside a Tokio runtime.
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_options(
        paths: AppPaths,
        runtime: Option<Arc<Runtime>>,
        startup_error: Option<String>,
        profiles: Arc<ProfileStore>,
        foreground_watcher: Arc<dyn ForegroundWatcher>,
        display_power_watcher: Arc<dyn DisplayPowerWatcher>,
        session_lock_watcher: Arc<dyn SessionLockWatcher>,
        base_capabilities: PlatformCapabilities,
        options: ServiceOptions,
    ) -> Arc<Self> {
        let init = match runtime {
            Some(rt) => RuntimeInit::Ready(rt),
            None => RuntimeInit::Failed(startup_error),
        };
        Self::start_internal(
            paths,
            init,
            profiles,
            foreground_watcher,
            display_power_watcher,
            session_lock_watcher,
            base_capabilities,
            options,
        )
    }

    /// Start the service before `Runtime::start` has finished so a local daemon can claim pipe
    /// ownership and serve `Hello` / metadata RPCs immediately while the runtime starts. Call
    /// [`Self::attach_runtime`] once `Runtime::start` finishes.
    #[allow(clippy::too_many_arguments)]
    pub fn start_deferred(
        paths: AppPaths,
        profiles: Arc<ProfileStore>,
        foreground_watcher: Arc<dyn ForegroundWatcher>,
        display_power_watcher: Arc<dyn DisplayPowerWatcher>,
        session_lock_watcher: Arc<dyn SessionLockWatcher>,
        base_capabilities: PlatformCapabilities,
        options: ServiceOptions,
    ) -> Arc<Self> {
        Self::start_internal(
            paths,
            RuntimeInit::Starting,
            profiles,
            foreground_watcher,
            display_power_watcher,
            session_lock_watcher,
            base_capabilities,
            options,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_internal(
        paths: AppPaths,
        init: RuntimeInit,
        profiles: Arc<ProfileStore>,
        foreground_watcher: Arc<dyn ForegroundWatcher>,
        display_power_watcher: Arc<dyn DisplayPowerWatcher>,
        session_lock_watcher: Arc<dyn SessionLockWatcher>,
        base_capabilities: PlatformCapabilities,
        options: ServiceOptions,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (runtime_events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (shutdown_tx, _) = watch::channel(false);
        let shutdown_requested = Arc::new(AtomicBool::new(false));
        let (end_session_tx, _) = watch::channel(false);
        let (tray_locale_tx, _) = watch::channel(profiles.locale());
        let store = crate::store::open_store(
            &paths,
            &options.app_version,
            &options.supported_api,
            options.exe_plugins_dir.clone(),
        );
        let apply_depth = Arc::new(AtomicUsize::new(0));
        let auto_profile = AutoProfileManager::new(foreground_watcher);

        let initial_slot = match &init {
            RuntimeInit::Starting => RuntimeSlot::Starting,
            RuntimeInit::Ready(rt) => RuntimeSlot::Ready(Arc::clone(rt)),
            RuntimeInit::Failed(err) => RuntimeSlot::Failed(err.clone()),
        };

        let end_session_notify = end_session_tx.clone();
        let end_session_flag = Arc::clone(&shutdown_requested);
        let end_session_guard =
            crate::platform::register_end_session_handler(Arc::new(move || {
                end_session_flag.store(true, Ordering::Release);
                let has_listener = end_session_notify.receiver_count() > 0;
                let _ = end_session_notify.send_replace(true);
                has_listener
            }));

        let svc = Arc::new(Self {
            paths,
            runtime: RwLock::new(initial_slot),
            options,
            profiles,
            store,
            store_summary: Mutex::new(None),
            tray_locale_tx,
            auto_profile,
            power: OnceLock::new(),
            mqtt: OnceLock::new(),
            openrgb: OnceLock::new(),
            http: RwLock::new(None),
            apply_depth,
            events,
            runtime_events,
            display_power_watcher,
            session_lock_watcher,
            base_capabilities,
            shutdown_tx,
            shutdown_requested,
            shutdown_started: AtomicBool::new(false),
            end_session_tx,
            end_session_guard: Mutex::new(Some(end_session_guard)),
        });

        if let RuntimeInit::Ready(rt) = init {
            svc.activate_runtime(&rt);
        }

        svc
    }

    /// Complete deferred runtime initialization started via [`Self::start_deferred`] and broadcast
    /// [`AppEvent::DaemonReady`]. Must be called inside a Tokio runtime.
    pub fn attach_runtime(self: &Arc<Self>, result: std::result::Result<Arc<Runtime>, String>) {
        if self.shutdown_requested.load(Ordering::Acquire)
            || self.shutdown_started.load(Ordering::Acquire)
        {
            if let Ok(rt) = result {
                rt.shutdown();
            }
            *self.runtime.write().unwrap_or_else(PoisonError::into_inner) =
                RuntimeSlot::Failed(None);
            return;
        }

        match result {
            Ok(rt) => {
                *self.runtime.write().unwrap_or_else(PoisonError::into_inner) =
                    RuntimeSlot::Ready(Arc::clone(&rt));
                self.activate_runtime(&rt);
            }
            Err(msg) => {
                tracing::error!("runtime failed to start: {msg}");
                *self.runtime.write().unwrap_or_else(PoisonError::into_inner) =
                    RuntimeSlot::Failed(Some(msg));
            }
        }
        self.emit(AppEvent::DaemonReady(self.daemon_status()));
    }

    fn activate_runtime(self: &Arc<Self>, rt: &Arc<Runtime>) {
        let (auto_rules, off_on_display_sleep, off_on_lock) = self.profiles.auto_profile_config();
        let shutdown_rx = self.shutdown_tx.subscribe();

        let p = PowerManager::start(
            Arc::clone(rt),
            Arc::clone(&self.display_power_watcher),
            Arc::clone(&self.session_lock_watcher),
            off_on_display_sleep,
            off_on_lock,
        );
        let _ = self.power.set(p);

        self.auto_profile.attach(AutoProfileContext {
            runtime: Arc::clone(rt),
            profiles: Arc::clone(&self.profiles),
            apply_depth: Arc::clone(&self.apply_depth),
            paths: self.paths.clone(),
            events: self.events.clone(),
            tokio_handle: tokio::runtime::Handle::current(),
        });

        // Debounced (500 ms trailing) auto-save writer for config.json.
        let autosave_notify = Arc::new(Notify::new());
        {
            let profiles_ref = Arc::clone(&self.profiles);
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
            let profiles_ref = Arc::clone(&self.profiles);
            let auto_ref = Arc::clone(&self.auto_profile);
            let depth_ref = Arc::clone(&self.apply_depth);
            let paths_ref = self.paths.clone();
            let events_tx = self.events.clone();
            let runtime_events_tx = self.runtime_events.clone();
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
                                let _ = runtime_events_tx.send(ev.clone());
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

        self.auto_profile.sync_rules(auto_rules);

        let mqtt_handle = mqtt::start_manager(
            self.profiles.mqtt_config(),
            Arc::clone(rt),
            self.events.clone(),
            self.options.broker_executable.clone(),
        );
        let _ = self.mqtt.set(mqtt_handle);

        if self.options.check_store_on_startup
            && self.store.is_configured()
            && self.store.settings().check_updates_on_startup
        {
            let svc_ref = Arc::clone(self);
            let mut stop_rx = self.shutdown_tx.subscribe();
            let delay = self.options.startup_store_check_delay;
            tokio::spawn(async move {
                tokio::select! {
                    () = tokio::time::sleep(delay) => {}
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            return;
                        }
                    }
                }
                let Some(rt) = svc_ref.current_runtime() else {
                    return;
                };
                let store = Arc::clone(&svc_ref.store);
                match tokio::task::spawn_blocking(move || {
                    crate::store::startup_store_summary(&store, &rt)
                })
                .await
                {
                    Ok(Ok(Some(summary))) => {
                        svc_ref.emit(AppEvent::StoreUpdates(summary));
                    }
                    Ok(Ok(None)) => {
                        svc_ref.set_store_summary(None);
                    }
                    Ok(Err(e)) => tracing::info!("plugin index check: {}", e.message),
                    Err(e) => tracing::warn!("plugin index check failed: {e}"),
                }
            });
        }

        let openrgb_handle = openrgb::start_server(
            self.profiles.openrgb_config(),
            Arc::clone(rt) as Arc<dyn ControlPlane>,
            Some(Arc::clone(self) as Arc<dyn zerorgb_openrgb::ProfileProvider>),
            self.events.clone(),
        );
        let _ = self.openrgb.set(openrgb_handle);

        if self.options.start_http {
            let http_cfg = self.profiles.http_config();
            let token = if http_cfg.enabled {
                self.profiles.ensure_http_token().unwrap_or_else(|e| {
                    tracing::warn!("cannot persist API token: {e:?}");
                    http_api::generate_token()
                })
            } else {
                self.profiles.http_token().unwrap_or_default()
            };
            let handle = http_api::start_server(
                http_cfg,
                token,
                Arc::clone(rt) as Arc<dyn ControlPlane>,
                Some(Arc::clone(self) as Arc<dyn zerorgb_http::ProfileProvider>),
                Some(Arc::clone(self) as Arc<dyn zerorgb_http::AssetProvider>),
                http_api::ServerInfo::detect(self.options.app_version.clone()),
                self.events.clone(),
            );
            self.attach_http(Arc::new(handle));
        }
    }

    pub fn current_runtime(&self) -> Option<Arc<Runtime>> {
        match &*self.runtime.read().unwrap_or_else(PoisonError::into_inner) {
            RuntimeSlot::Ready(rt) => Some(Arc::clone(rt)),
            RuntimeSlot::Starting | RuntimeSlot::Failed(_) => None,
        }
    }

    pub fn daemon_status(&self) -> DaemonStatusPayload {
        match &*self.runtime.read().unwrap_or_else(PoisonError::into_inner) {
            RuntimeSlot::Starting => DaemonStatusPayload {
                ready: false,
                starting: true,
                startup_error: None,
            },
            RuntimeSlot::Ready(_) => DaemonStatusPayload {
                ready: true,
                starting: false,
                startup_error: None,
            },
            RuntimeSlot::Failed(err) => DaemonStatusPayload {
                ready: true,
                starting: false,
                startup_error: err.clone(),
            },
        }
    }

    pub fn subscribe_runtime_events(&self) -> broadcast::Receiver<zerorgb_api::Event> {
        self.runtime_events.subscribe()
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn profiles(&self) -> &Arc<ProfileStore> {
        &self.profiles
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn store_summary(&self) -> Option<StoreSummaryPayload> {
        self.store_summary
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set_store_summary(&self, summary: Option<StoreSummaryPayload>) {
        *self
            .store_summary
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = summary;
    }

    pub fn auto_profile(&self) -> &Arc<AutoProfileManager> {
        &self.auto_profile
    }

    pub fn power(&self) -> Option<&Arc<PowerManager>> {
        self.power.get()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<AppEvent> {
        self.events.subscribe()
    }

    /// Subscribe to [`AppEvent`]s and also return any cached replay events (such as the latest
    /// startup `StoreUpdates` summary) so late-attaching clients never miss startup notifications.
    pub fn subscribe_events_with_replay(&self) -> (broadcast::Receiver<AppEvent>, Vec<AppEvent>) {
        let rx = self.events.subscribe();
        let mut replay = Vec::new();
        if let Some(summary) = self.store_summary() {
            replay.push(AppEvent::StoreUpdates(summary));
        }
        (rx, replay)
    }

    pub fn event_sender(&self) -> &broadcast::Sender<AppEvent> {
        &self.events
    }

    pub fn emit(&self, ev: AppEvent) {
        if let AppEvent::StoreUpdates(ref summary) = ev {
            self.set_store_summary(Some(summary.clone()));
        }
        let _ = self.events.send(ev);
    }

    pub fn emit_profiles_changed(&self) {
        self.emit(AppEvent::ProfilesChanged(self.profiles.changed_payload()));
    }

    pub fn emit_device_states(&self, ids: &[DeviceId]) {
        if let Some(rt) = self.current_runtime() {
            profiles::emit_device_states(&self.events, &rt, ids);
        }
    }

    pub fn platform_capabilities(&self) -> PlatformCapabilities {
        let mut caps = self.base_capabilities;
        caps.display_power_watch = self.display_power_watcher.is_available();
        caps.session_lock_watch = self.session_lock_watcher.is_available();
        caps
    }

    pub fn daemon_elevation_status(&self) -> DaemonElevationStatus {
        DaemonElevationStatus {
            is_elevated: crate::platform::is_elevated(),
            run_as_admin: self.base_capabilities.elevation && self.profiles.run_as_admin(),
        }
    }

    pub fn set_run_as_admin(&self, enabled: bool) -> Result<DaemonElevationStatus> {
        if enabled && !self.base_capabilities.elevation {
            return Err(ApiError::with_key(
                ErrorCode::Unsupported,
                "errors.admin.unsupported",
                "administrator elevation is only supported on Windows",
            ));
        }
        self.profiles.set_run_as_admin(enabled)?;
        Ok(self.daemon_elevation_status())
    }

    fn require_runtime(&self) -> Result<Arc<Runtime>> {
        match &*self.runtime.read().unwrap_or_else(PoisonError::into_inner) {
            RuntimeSlot::Ready(rt) => Ok(Arc::clone(rt)),
            RuntimeSlot::Starting => Err(ApiError::with_key(
                ErrorCode::Internal,
                "errors.daemon.starting",
                "background service is still starting",
            )),
            RuntimeSlot::Failed(err) => Err(ApiError::with_key(
                ErrorCode::Internal,
                "errors.runtime.unavailable",
                err.clone().unwrap_or_else(|| "runtime not running".into()),
            )),
        }
    }

    pub fn profile_list(&self) -> Vec<ProfileMeta> {
        self.profiles.list()
    }

    pub fn profile_active(&self) -> Option<String> {
        self.profiles.active()
    }

    pub fn profile_save(&self, name: String, id: Option<String>) -> Result<ProfileMeta> {
        let rt = self.require_runtime()?;
        let devices = capture::capture(&rt)?;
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
        let touched = apply::apply(&rt, &profile, &self.paths);
        profiles::emit_device_states(&self.events, &rt, &touched);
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
        let (rules, _, _) = self.profiles.auto_profile_config();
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
        let (rules, off_on_display_sleep, off_on_lock) = self.profiles.auto_profile_config();
        AutoProfileConfig {
            rules,
            off_on_display_sleep,
            off_on_lock,
        }
    }

    pub fn set_auto_profile_config(&self, config: AutoProfileConfig) -> Result<AutoProfileConfig> {
        let (rules, off_on_display_sleep, off_on_lock) = self.profiles.set_auto_profile_config(
            &config.rules,
            config.off_on_display_sleep,
            config.off_on_lock,
        )?;
        if self.current_runtime().is_some() {
            self.auto_profile.sync_rules(rules.clone());
            if let Some(power) = self.power.get() {
                power.set_display_off_enabled(off_on_display_sleep);
                power.set_lock_off_enabled(off_on_lock);
            }
        }
        Ok(AutoProfileConfig {
            rules,
            off_on_display_sleep,
            off_on_lock,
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
        match &*self.runtime.read().unwrap_or_else(PoisonError::into_inner) {
            RuntimeSlot::Failed(err) => err.clone(),
            RuntimeSlot::Starting | RuntimeSlot::Ready(_) => None,
        }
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

    pub async fn get_foreground_helper(&self) -> ForegroundHelper {
        self.auto_profile.helper_status().await
    }

    pub async fn install_foreground_helper(&self) -> Result<ForegroundHelper> {
        self.auto_profile
            .install_helper()
            .await
            .map_err(|e| ApiError::new(ErrorCode::Internal, format!("GNOME extension: {e}")))
    }

    pub fn i18n_catalog(&self) -> Catalog {
        let plugins: Vec<PluginDir> = match self
            .current_runtime()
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
        self.profiles.set_locale(Some(tag.to_owned()))?;
        let _ = self.tray_locale_tx.send_replace(Some(tag.to_owned()));
        Ok(())
    }

    /// Update the active tray menu locale without persisting it to `config.json`.
    pub fn apply_tray_locale(&self, tag: &str) -> Result<()> {
        i18n::validate_tag(tag)?;
        let _ = self.tray_locale_tx.send_replace(Some(tag.to_owned()));
        Ok(())
    }

    pub fn tray_locale(&self) -> Option<String> {
        self.tray_locale_tx.borrow().clone()
    }

    pub fn subscribe_tray_locale(&self) -> watch::Receiver<Option<String>> {
        self.tray_locale_tx.subscribe()
    }

    pub fn skipped_update_version(&self) -> Option<String> {
        self.profiles.skipped_update_version()
    }

    pub fn set_skipped_update_version(&self, version: Option<String>) -> Result<()> {
        self.profiles.set_skipped_update_version(version)
    }

    /// Attach or replace the host [`HttpControl`] handle used for HTTP server updates.
    pub fn attach_http(&self, control: Arc<dyn HttpControl>) {
        let prev = self
            .http
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(control);
        if let Some(old) = prev {
            old.shutdown();
        }
    }

    fn http_control(&self) -> Option<Arc<dyn HttpControl>> {
        self.http
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn get_mqtt_config(&self) -> MqttConfig {
        self.profiles.mqtt_config()
    }

    pub fn set_mqtt_config(&self, config: MqttConfig) -> Result<MqttConfig> {
        let normalized = mqtt::validate_config(config)?;
        self.profiles.set_mqtt_config(&normalized)?;
        if let Some(mqtt) = self.mqtt.get() {
            mqtt.update_config(normalized.clone());
        }
        Ok(normalized)
    }

    pub fn get_mqtt_status(&self) -> MqttStatus {
        self.mqtt
            .get()
            .map_or(MqttStatus::Disconnected, MqttManagerHandle::status)
    }

    pub fn get_mqtt_broker_status(&self) -> BrokerStatus {
        self.mqtt
            .get()
            .map(MqttManagerHandle::broker_status)
            .unwrap_or_default()
    }

    pub async fn test_mqtt_connection(&self, config: MqttConfig) -> Result<()> {
        mqtt::test_connection(config).await
    }

    pub fn get_discovered_mqtt_lights(&self) -> Vec<DiscoveredMqttLight> {
        self.mqtt
            .get()
            .map(MqttManagerHandle::discovered_lights)
            .unwrap_or_default()
    }

    pub fn scan_mqtt_mdns(&self) {
        if let Some(mqtt) = self.mqtt.get() {
            mqtt.scan_mdns();
        }
    }

    /// One-step scan: validate, enable, save, connect/update manager, and re-request discovery.
    pub fn scan_mqtt(&self, config: MqttConfig) -> Result<MqttConfig> {
        let normalized = mqtt::prepare_scan_config(config)?;
        self.profiles.set_mqtt_config(&normalized)?;
        if let Some(mqtt) = self.mqtt.get() {
            mqtt.update_config(normalized.clone());
            mqtt.rescan();
        }
        Ok(normalized)
    }

    pub fn get_mqtt_subscriptions(&self) -> Vec<String> {
        self.mqtt
            .get()
            .map(MqttManagerHandle::subscribed_topics)
            .unwrap_or_default()
    }

    pub fn get_openrgb_server(&self) -> OpenRgbInfo {
        OpenRgbInfo {
            config: self.profiles.openrgb_config(),
            status: self
                .openrgb
                .get()
                .map_or(OpenRgbStatus::Disabled, OpenRgbServerHandle::status),
            clients: self
                .openrgb
                .get()
                .map(OpenRgbServerHandle::clients)
                .unwrap_or_default(),
        }
    }

    pub fn set_openrgb_server_config(&self, config: OpenRgbConfig) -> Result<OpenRgbInfo> {
        let config = openrgb::validate_config(config)?;
        self.profiles.set_openrgb_config(&config)?;
        if let Some(h) = self.openrgb.get() {
            h.update_config(config);
        }
        Ok(self.get_openrgb_server())
    }

    pub fn get_http_api(&self) -> HttpApiInfo {
        HttpApiInfo {
            config: self.profiles.http_config(),
            status: self.get_http_api_status(),
            token: self.profiles.http_token(),
        }
    }

    /// Save HTTP API settings (generating a bearer token on first enable). Rejects disabling
    /// HTTP (`enabled: false`) when requested over HTTP (`Origin::Api`).
    pub fn set_http_api_config(&self, config: HttpConfig, origin: Origin) -> Result<HttpApiInfo> {
        let config = http_api::validate_config(config, origin)?;
        if config.enabled {
            let token = self.profiles.ensure_http_token()?;
            if let Some(h) = self.http_control() {
                h.set_token(token);
            }
        }
        self.profiles.set_http_config(&config)?;
        if let Some(h) = self.http_control() {
            h.update_config(config);
        }
        Ok(self.get_http_api())
    }

    /// Replace the HTTP API bearer token; clients using the old token are locked out immediately.
    pub fn regenerate_http_token(&self) -> Result<String> {
        let token = http_api::generate_token();
        self.profiles.set_http_token(&token)?;
        if let Some(h) = self.http_control() {
            h.set_token(token.clone());
        }
        Ok(token)
    }

    pub fn get_http_api_status(&self) -> HttpStatus {
        self.http_control()
            .map_or(HttpStatus::Disabled, |h| h.status())
    }

    pub fn delete_managed_asset(&self, id: &str) -> Result<()> {
        crate::assets::delete_managed_asset(&self.paths, id)
    }

    // ---- Store ----

    pub fn store_index(&self, refresh: bool) -> Result<IndexView> {
        let rt = self.require_runtime()?;
        crate::store::store_index(&self.store, &rt, refresh)
    }

    pub fn store_updates(&self) -> Result<Vec<UpdateInfo>> {
        let rt = self.require_runtime()?;
        crate::store::store_updates(&self.store, &rt)
    }

    pub fn store_recommendations(&self) -> Result<Vec<Recommendation>> {
        let rt = self.require_runtime()?;
        crate::store::store_recommendations(&self.store, &rt)
    }

    pub fn store_install(&self, id: &str) -> Result<InstalledRecord> {
        let rt = self.require_runtime()?;
        crate::store::store_install(&self.store, &rt, id)
    }

    pub fn store_uninstall(&self, id: &str) -> Result<()> {
        let rt = self.require_runtime()?;
        crate::store::store_uninstall(&self.store, &rt, id)
    }

    pub fn store_installed(&self) -> Result<Vec<InstalledView>> {
        let rt = self.require_runtime()?;
        crate::store::store_installed(&self.store, &rt)
    }

    pub fn store_get_settings(&self) -> StoreSettingsView {
        crate::store::store_get_settings(&self.store)
    }

    pub fn store_set_settings(&self, settings: &StoreSettings) -> Result<()> {
        crate::store::store_set_settings(&self.store, settings)
    }

    pub fn store_install_widget(&self, id: &str) -> Result<InstalledRecord> {
        crate::store::store_install_widget(&self.store, id)
    }

    pub fn store_uninstall_widget(&self, id: &str) -> Result<()> {
        crate::store::store_uninstall_widget(&self.store, id)
    }

    pub fn store_install_design(&self, id: &str) -> Result<InstallDesignOutcome> {
        crate::store::store_install_design(&self.store, id)
    }

    pub fn store_uninstall_design(&self, id: &str) -> Result<()> {
        crate::store::store_uninstall_design(&self.store, id)
    }

    // ---- Canvases & Designs ----

    pub fn list_canvases(&self) -> Result<Vec<SavedCanvasSummary>> {
        canvases::list_canvases(&self.paths)
    }

    pub fn import_canvas_asset(&self, source: &str) -> Result<String> {
        crate::assets::import_canvas_asset_from_path(&self.paths, source)
    }

    pub fn save_canvas(&self, design: SavedCanvasDesign) -> Result<SavedCanvasSummary> {
        canvases::save_canvas(&self.paths, design)
    }

    pub fn rename_canvas(&self, id: &str, name: &str) -> Result<SavedCanvasSummary> {
        canvases::rename_canvas(&self.paths, id, name)
    }

    pub fn duplicate_canvas(
        &self,
        id: &str,
        new_id: &str,
        new_name: String,
        updated_at: u64,
    ) -> Result<SavedCanvasSummary> {
        canvases::duplicate_canvas(&self.paths, id, new_id, new_name, updated_at)
    }

    pub fn delete_canvas(&self, id: &str) -> Result<()> {
        canvases::delete_canvas(&self.paths, id)
    }

    pub fn export_canvas_zip(&self, id: &str, zip_path: &Path) -> Result<()> {
        let bytes = canvases::export_canvas_zip_bytes(&self.paths, id)?;
        std::fs::write(zip_path, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    }

    pub fn export_canvas_data_zip(&self, design: SavedCanvasDesign, zip_path: &Path) -> Result<()> {
        let bytes = canvases::export_canvas_data_zip_bytes(&self.paths, design)?;
        std::fs::write(zip_path, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    }

    pub fn export_design_template_zip(&self, id: &str, zip_path: &Path) -> Result<()> {
        let bytes = canvases::export_design_template_zip_bytes(&self.paths, id)?;
        std::fs::write(zip_path, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
    }

    pub fn import_design_zip(&self, zip_path: &Path) -> Result<ImportedDesign> {
        let bytes = std::fs::read(zip_path)
            .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
        canvases::import_design_zip_bytes(&self.paths, &self.store, &bytes)
    }

    pub fn import_package_zip(&self, zip_path: &Path) -> Result<ImportedPackageSummary> {
        let bytes = std::fs::read(zip_path)
            .map_err(|e| ApiError::new(ErrorCode::InvalidArgument, e.to_string()))?;
        canvases::import_package_zip_bytes(&self.paths, &self.store, &bytes)
    }

    pub fn list_design_templates(&self) -> Vec<serde_json::Value> {
        canvases::list_design_templates(&self.paths)
    }

    pub fn list_local_designs(&self) -> Result<Vec<LocalDesignSummary>> {
        canvases::list_local_designs(&self.paths, &self.store)
    }

    pub fn apply_canvas_to_screen(
        &self,
        device: String,
        display: String,
        id: String,
    ) -> Result<()> {
        let rt = self.require_runtime()?;
        canvases::apply_canvas_to_screen(&self.paths, rt.as_ref(), device, display, &id)
    }

    pub fn preview_widget_sample(
        &self,
        layer: CanvasLayer,
        width: u32,
        height: u32,
    ) -> Result<String> {
        canvases::preview_widget_sample(&self.paths, layer, width, height)
    }

    pub fn preview_design_thumbnail(&self, req: PreviewThumbnailRequest) -> Result<String> {
        canvases::preview_design_thumbnail(&self.paths, req)
    }

    // ---- HTML Widgets ----

    pub fn list_html_widgets(&self) -> Vec<HtmlWidgetSummary> {
        let rt = self.current_runtime();
        let sensors = rt.as_ref().map(|r| r.sensors().as_ref());
        html_widgets::list_html_widgets(&self.paths, sensors, &self.store)
    }

    pub fn get_html_widget(&self, id: &str) -> Result<HtmlWidgetSource> {
        html_widgets::get_html_widget(&self.paths, id)
    }

    pub fn save_html_widget(
        &self,
        manifest: WidgetManifest,
        html: String,
        css: String,
    ) -> Result<Vec<Diagnostic>> {
        html_widgets::save_html_widget(&self.paths, &self.store, manifest, html, css)
    }

    pub fn create_html_widget(
        &self,
        id: String,
        name: String,
        example_id: Option<String>,
    ) -> Result<WidgetManifest> {
        html_widgets::create_html_widget(&self.paths, id, name, example_id)
    }

    pub fn import_html_widget(&self, zip_path: &Path) -> Result<WidgetManifest> {
        let bytes = std::fs::read(zip_path).map_err(|e| {
            ApiError::with_key(
                ErrorCode::InvalidArgument,
                "errors.html.invalidZip",
                e.to_string(),
            )
        })?;
        html_widgets::import_html_widget_bytes(&self.paths, &self.store, &bytes)
    }

    pub fn export_html_widget(&self, id: &str, zip_path: &Path) -> Result<()> {
        let bytes = html_widgets::export_html_widget_bytes(&self.paths, id)?;
        std::fs::write(zip_path, bytes).map_err(|e| {
            ApiError::with_key(
                ErrorCode::Internal,
                "errors.html.renderFailed",
                e.to_string(),
            )
        })
    }

    pub fn delete_html_widget(&self, id: &str) -> Result<()> {
        html_widgets::delete_html_widget(&self.paths, id)
    }

    pub fn preview_html(&self, req: HtmlPreviewRequest) -> Result<HtmlPreviewResult> {
        let rt = self.current_runtime();
        let sensors = rt.as_ref().map(|r| r.sensors().as_ref());
        html_widgets::preview_html(&self.paths, sensors, req)
    }

    pub fn html_context_sample(&self) -> TemplateContext {
        let rt = self.current_runtime();
        let sensors = rt.as_ref().map(|r| r.sensors().as_ref());
        html_widgets::html_context_sample(sensors)
    }

    pub fn html_engine_status(&self) -> HtmlEngineStatus {
        html_widgets::html_engine_status()
    }

    pub fn html_engine_download(&self, target: Option<&Path>) -> Result<HtmlEngineStatus> {
        let default_target;
        let dest = if let Some(p) = target {
            p
        } else {
            default_target = default_engine_install_path(&self.paths);
            &default_target
        };
        html_widgets::html_engine_download(dest, |p| {
            self.emit(AppEvent::HtmlEngineProgress(p));
        })
    }

    /// Ask any host running this service (e.g. `zerorgb daemon`) to shut down cleanly.
    pub fn request_shutdown(&self) {
        self.shutdown_requested.store(true, Ordering::Release);
        let _ = self.end_session_tx.send_replace(true);
    }

    /// True if a shutdown was requested via `WM_ENDSESSION` or [`Self::request_shutdown`].
    pub fn is_shutdown_requested(&self) -> bool {
        self.shutdown_requested.load(Ordering::Acquire)
    }

    /// Wait until a clean shutdown is requested (for example, Windows `WM_ENDSESSION`).
    pub async fn wait_for_shutdown_request(&self) {
        let mut rx = self.end_session_tx.subscribe();
        if self.is_shutdown_requested() || *rx.borrow_and_update() {
            return;
        }
        while rx.changed().await.is_ok() {
            if self.is_shutdown_requested() || *rx.borrow_and_update() {
                return;
            }
        }
    }

    /// Flush deferred config writes and stop network services, watchers, and background tasks.
    pub fn shutdown(&self) {
        self.shutdown_started.store(true, Ordering::Release);
        if let Some(mqtt) = self.mqtt.get() {
            mqtt.shutdown();
        }
        if let Some(http) = self.http_control() {
            http.shutdown();
        }
        if let Some(openrgb) = self.openrgb.get() {
            openrgb.shutdown();
        }
        let _ = self.shutdown_tx.send(true);
        self.auto_profile.shutdown();
        if let Some(power) = self.power.get() {
            power.shutdown();
        }
        let _ = self.profiles.flush();
        if let Some(guard) = self
            .end_session_guard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            guard.signal_shutdown_complete();
        }
    }
}

fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".zerorgb-write-test-{}", std::process::id()));
    if std::fs::write(&probe, b"ok").is_ok() {
        let _ = std::fs::remove_file(&probe);
        true
    } else {
        false
    }
}

fn default_engine_install_path(paths: &AppPaths) -> PathBuf {
    if let Some(sibling) = zerorgb_runtime::html_sidecar::sibling_engine_path() {
        if sibling.is_file() && sibling.parent().is_some_and(dir_is_writable) {
            return sibling;
        }
    }
    paths
        .bin_dir
        .join(zerorgb_runtime::html_sidecar::RENDERER_EXE_NAME)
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

impl zerorgb_http::AssetProvider for ProfileService {
    fn delete_asset(&self, id: &str) -> Result<()> {
        self.delete_managed_asset(id)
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
                displays: vec![zerorgb_core::display::DisplayInfo {
                    id: "lcd".into(),
                    name: "LCD".into(),
                    width: 16,
                    height: 16,
                    shape: zerorgb_core::display::DisplayShape::default(),
                    format: zerorgb_core::display::ImageFormat::Rgb888,
                    max_fps: 20,
                    max_bytes: None,
                    has_brightness: true,
                    keepalive_ms: None,
                    rotation_offset: 0,
                    layers: None,
                }],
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

    struct FixedLockWatcher {
        available: bool,
        callback: Mutex<Option<DisplayCallback>>,
    }
    impl SessionLockWatcher for FixedLockWatcher {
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
            Arc::new(crate::watchers::NoopSessionLockWatcher),
            PlatformCapabilities::default(),
        );
        assert!(!svc.platform_capabilities().display_power_watch);
        assert!(!svc.platform_capabilities().session_lock_watch);

        let mut rx = svc.subscribe_events();
        let meta = svc.profile_save("Night".into(), None).unwrap();
        assert_eq!(svc.profile_active().as_deref(), Some(meta.id.as_str()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let mut saw_saved_profile = false;
        while tokio::time::Instant::now() < deadline && !saw_saved_profile {
            if let Ok(Ok(AppEvent::ProfilesChanged(p))) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            {
                if p.active.as_deref() == Some(meta.id.as_str()) {
                    saw_saved_profile = true;
                }
            }
        }
        assert!(saw_saved_profile);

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
            Arc::new(crate::watchers::NoopSessionLockWatcher),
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
            Arc::new(crate::watchers::NoopSessionLockWatcher),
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
                off_on_lock: true,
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

    #[tokio::test]
    async fn service_manages_mqtt_openrgb_and_http_api_with_secrets_and_events() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let rt = start_rt(&paths);
        let secrets: Arc<dyn crate::secrets::SecretStore> = Arc::new(MemorySecretStore::new());
        let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
        let svc = ProfileService::start(
            paths.clone(),
            Some(Arc::clone(&rt)),
            None,
            Arc::clone(&profiles),
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            Arc::new(crate::watchers::NoopSessionLockWatcher),
            PlatformCapabilities::default(),
        );
        let mut rx = svc.subscribe_events();

        // MQTT config + secrets stay out of config.json; scan_mqtt enables client.
        let mqtt_cfg = MqttConfig {
            host: "127.0.0.1".into(),
            port: 1883,
            password: Some("mqtt-secret".into()),
            ..Default::default()
        };
        let saved_mqtt = svc.set_mqtt_config(mqtt_cfg).unwrap();
        assert_eq!(saved_mqtt.password.as_deref(), Some("mqtt-secret"));
        assert_eq!(
            svc.get_mqtt_config().password.as_deref(),
            Some("mqtt-secret")
        );
        let disk = std::fs::read_to_string(paths.config_file()).unwrap();
        assert!(!disk.contains("mqtt-secret"));

        let scanned = svc
            .scan_mqtt(MqttConfig {
                host: "127.0.0.1".into(),
                port: 1883,
                ..Default::default()
            })
            .unwrap();
        assert!(scanned.enabled);
        assert_eq!(svc.get_discovered_mqtt_lights(), []);
        svc.scan_mqtt_mdns();
        let _ = svc.get_mqtt_subscriptions();
        assert!(!svc.get_mqtt_broker_status().listening);

        // OpenRGB server starts and emits OpenRgbStatus::Listening.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let openrgb_port = listener.local_addr().unwrap().port();
        drop(listener);
        let orgb_info = svc
            .set_openrgb_server_config(OpenRgbConfig {
                enabled: true,
                port: openrgb_port,
                allow_lan: false,
                keep_last_colors: true,
            })
            .unwrap();
        assert!(orgb_info.config.enabled);
        assert_eq!(svc.get_openrgb_server().config.port, openrgb_port);

        // HTTP API generates bearer token on enable, emits HttpStatus::Listening, and prevents
        // self-lockout over Origin::Api while allowing Origin::Ui to disable it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let http_port = listener.local_addr().unwrap().port();
        drop(listener);
        let http_info = svc
            .set_http_api_config(
                HttpConfig {
                    enabled: true,
                    port: http_port,
                    allow_lan: false,
                    allowed_origins: vec![],
                },
                Origin::Ui,
            )
            .unwrap();
        let first_token = http_info.token.clone().expect("token generated");
        assert_ne!(first_token, "");
        assert!(!std::fs::read_to_string(paths.config_file())
            .unwrap()
            .contains(&first_token));

        let lockout = svc
            .set_http_api_config(
                HttpConfig {
                    enabled: false,
                    port: http_port,
                    allow_lan: false,
                    allowed_origins: vec![],
                },
                Origin::Api,
            )
            .unwrap_err();
        assert_eq!(lockout.code, ErrorCode::InvalidArgument);
        assert_eq!(
            lockout.key.as_deref(),
            Some("errors.http.cannotDisableOverHttp")
        );

        let rotated = svc.regenerate_http_token().unwrap();
        assert_ne!(rotated, first_token);
        assert_eq!(svc.get_http_api().token.as_deref(), Some(rotated.as_str()));

        let mut saw_openrgb_listening = false;
        let mut saw_http_listening = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline
            && (!saw_openrgb_listening || !saw_http_listening)
        {
            if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
                match ev {
                    AppEvent::OpenRgbStatus(OpenRgbStatus::Listening { addr })
                        if addr.ends_with(&format!(":{openrgb_port}")) =>
                    {
                        saw_openrgb_listening = true;
                    }
                    AppEvent::HttpStatus(HttpStatus::Listening { addr })
                        if addr.ends_with(&format!(":{http_port}")) =>
                    {
                        saw_http_listening = true;
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_openrgb_listening);
        assert!(saw_http_listening);

        // Origin::Ui is allowed to disable HTTP.
        let disabled = svc
            .set_http_api_config(
                HttpConfig {
                    enabled: false,
                    port: http_port,
                    allow_lan: false,
                    allowed_origins: vec![],
                },
                Origin::Ui,
            )
            .unwrap();
        assert!(!disabled.config.enabled);

        svc.shutdown();
        rt.shutdown();

        // Verify injectable broker_executable is wired through ServiceOptions.
        let dir2 = tempfile::tempdir().unwrap();
        let paths2 = AppPaths::with_config_dir(dir2.path());
        let rt2 = start_rt(&paths2);
        let secrets2: Arc<dyn crate::secrets::SecretStore> = Arc::new(MemorySecretStore::new());
        let profiles2 = Arc::new(ProfileStore::from_paths(&paths2, secrets2));
        let svc2 = ProfileService::start_with_options(
            paths2,
            Some(Arc::clone(&rt2)),
            None,
            profiles2,
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            Arc::new(crate::watchers::NoopSessionLockWatcher),
            PlatformCapabilities::default(),
            ServiceOptions {
                app_version: "0.3.2".into(),
                broker_executable: Some(PathBuf::from("nonexistent-zerorgb-broker-exe")),
                start_http: false,
                check_store_on_startup: false,
                ..Default::default()
            },
        );
        let mut builtin_cfg = MqttConfig {
            mode: zerorgb_mqtt::MqttMode::BuiltIn,
            ..Default::default()
        };
        builtin_cfg.builtin.enabled = true;
        builtin_cfg.builtin.password = Some("secret-pw".into());
        svc2.set_mqtt_config(builtin_cfg).unwrap();
        let st = svc2.get_mqtt_broker_status();
        assert!(!st.listening);
        assert!(
            st.error
                .as_deref()
                .is_some_and(|e| e.contains("cannot start the built-in broker process")),
            "{st:?}"
        );
        svc2.shutdown();
        zerorgb_mqtt::broker::set_executable(None);
        rt2.shutdown();
    }

    #[tokio::test]
    async fn service_supports_injected_http_control() {
        struct MockHttp(Mutex<(Vec<HttpConfig>, Vec<String>, bool)>);
        impl HttpControl for MockHttp {
            fn update_config(&self, config: HttpConfig) {
                self.0.lock().unwrap().0.push(config);
            }
            fn set_token(&self, token: String) {
                self.0.lock().unwrap().1.push(token);
            }
            fn status(&self) -> HttpStatus {
                HttpStatus::Listening {
                    addr: "127.0.0.1:6743".into(),
                }
            }
            fn shutdown(&self) {
                self.0.lock().unwrap().2 = true;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let secrets = Arc::new(MemorySecretStore::new());
        let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
        let svc = ProfileService::start_with_options(
            paths,
            None,
            None,
            profiles,
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            Arc::new(crate::watchers::NoopSessionLockWatcher),
            PlatformCapabilities::default(),
            ServiceOptions {
                start_http: false,
                check_store_on_startup: false,
                ..Default::default()
            },
        );
        let mock = Arc::new(MockHttp(Mutex::new((vec![], vec![], false))));
        svc.attach_http(Arc::clone(&mock) as Arc<dyn HttpControl>);

        assert_eq!(
            svc.get_http_api_status(),
            HttpStatus::Listening {
                addr: "127.0.0.1:6743".into()
            }
        );
        let info = svc
            .set_http_api_config(
                HttpConfig {
                    enabled: true,
                    ..Default::default()
                },
                Origin::Ui,
            )
            .unwrap();
        let new_tok = svc.regenerate_http_token().unwrap();
        svc.shutdown();

        let state = mock.0.lock().unwrap();
        assert_eq!(state.0.len(), 1);
        assert!(state.0[0].enabled);
        assert_eq!(state.1, vec![info.token.unwrap(), new_tok]);
        assert!(state.2);
    }

    #[tokio::test]
    async fn service_turns_off_and_restores_lighting_and_displays_on_lock_and_display_sleep() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let rt = start_rt(&paths);
        let secrets = Arc::new(MemorySecretStore::new());
        let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
        let disp_watcher = Arc::new(FixedDisplayWatcher {
            available: true,
            callback: Mutex::new(None),
        });
        let lock_watcher = Arc::new(FixedLockWatcher {
            available: true,
            callback: Mutex::new(None),
        });
        let svc = ProfileService::start(
            paths.clone(),
            Some(Arc::clone(&rt)),
            None,
            Arc::clone(&profiles),
            Arc::new(NoopForegroundWatcher),
            Arc::clone(&disp_watcher) as Arc<dyn DisplayPowerWatcher>,
            Arc::clone(&lock_watcher) as Arc<dyn SessionLockWatcher>,
            PlatformCapabilities::default(),
        );
        assert!(svc.platform_capabilities().display_power_watch);
        assert!(svc.platform_capabilities().session_lock_watch);
        assert!(!svc.get_auto_profile_config().off_on_lock);

        let color = LightingMode::Static {
            color: Rgb::new(0x10, 0x20, 0x30),
        };
        let lcd_state = zerorgb_core::display::DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x40, 0x50, 0x60),
            },
            brightness: 75,
            rotation: 180,
            hardware_layers: None,
        };
        svc.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(DEV_ID.into()),
                    zone: "z0".into(),
                },
                mode: color.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        svc.execute(
            Command::SetDisplay {
                device: DeviceId(DEV_ID.into()),
                display: "lcd".into(),
                state: lcd_state.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();

        svc.set_auto_profile_config(AutoProfileConfig {
            rules: vec![],
            off_on_display_sleep: true,
            off_on_lock: true,
        })
        .unwrap();

        let current = || {
            let Response::Devices(devs) = svc.query(Query::Devices).unwrap() else {
                panic!("expected devices");
            };
            (
                devs[0].lighting.get("z0").unwrap().mode.clone(),
                devs[0].displays.get("lcd").unwrap().state.clone(),
            )
        };

        // Wait for runtime event loop to autosave color + lcd_state into the active profile.
        tokio::time::sleep(Duration::from_millis(650)).await;

        // Lock turns both lighting and display off via overrides (without overwriting profile).
        (lock_watcher.callback.lock().unwrap().as_ref().unwrap())(true);
        tokio::time::sleep(Duration::from_millis(650)).await;
        let (z, d) = current();
        assert_eq!(z, LightingMode::Off);
        assert_eq!(d.mode, DisplayMode::Off);

        // Display sleep + wake while locked keeps both off.
        (disp_watcher.callback.lock().unwrap().as_ref().unwrap())(true);
        (disp_watcher.callback.lock().unwrap().as_ref().unwrap())(false);
        assert_eq!(current().0, LightingMode::Off);
        assert_eq!(current().1.mode, DisplayMode::Off);

        // Unlock restores both lighting and display.
        (lock_watcher.callback.lock().unwrap().as_ref().unwrap())(false);
        let (z, d) = current();
        assert_eq!(z, color);
        assert_eq!(d, lcd_state);

        // Lock again and shut down while locked without unlocking.
        (lock_watcher.callback.lock().unwrap().as_ref().unwrap())(true);
        assert_eq!(current().0, LightingMode::Off);
        svc.shutdown();
        rt.shutdown();

        // Reloading config.json + state.json into a new runtime/service must NOT come back Off.
        let reloaded = Arc::new(ProfileStore::from_paths(
            &paths,
            Arc::new(MemorySecretStore::new()),
        ));
        assert_eq!(reloaded.auto_profile_config(), (vec![], true, true));
        let rt2 = start_rt(&paths);
        let svc2 = ProfileService::start(
            paths,
            Some(Arc::clone(&rt2)),
            None,
            reloaded,
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            Arc::new(crate::watchers::NoopSessionLockWatcher),
            PlatformCapabilities::default(),
        );
        let Response::Devices(devs2) = svc2.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        assert_eq!(devs2[0].lighting.get("z0").unwrap().mode, color);
        assert!(!devs2[0].lighting.get("z0").unwrap().overridden);
        assert_eq!(devs2[0].displays.get("lcd").unwrap().state, lcd_state);
        assert!(!devs2[0].displays.get("lcd").unwrap().overridden);
        svc2.shutdown();
        rt2.shutdown();
    }

    #[tokio::test]
    async fn service_caches_store_summary_replays_to_subscribers_and_tracks_tray_locale() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let profiles = Arc::new(ProfileStore::from_paths(
            &paths,
            Arc::new(MemorySecretStore::new()),
        ));
        let svc = ProfileService::start_with_options(
            paths,
            None,
            None,
            profiles,
            Arc::new(NoopForegroundWatcher),
            Arc::new(crate::watchers::NoopDisplayPowerWatcher),
            Arc::new(crate::watchers::NoopSessionLockWatcher),
            PlatformCapabilities::default(),
            ServiceOptions {
                start_http: false,
                check_store_on_startup: false,
                ..Default::default()
            },
        );

        assert_eq!(svc.store_summary(), None);
        assert!(svc.store_get_settings().configured);

        let summary = StoreSummaryPayload {
            updates: 3,
            recommendations: 1,
        };
        svc.emit(AppEvent::StoreUpdates(summary.clone()));
        assert_eq!(svc.store_summary(), Some(summary.clone()));

        let (_rx, replay) = svc.subscribe_events_with_replay();
        assert_eq!(replay, vec![AppEvent::StoreUpdates(summary)]);

        // Tray locale updates via apply_tray_locale (non-persisted) and set_locale (persisted).
        let mut tray_rx = svc.subscribe_tray_locale();
        assert_eq!(svc.tray_locale(), None);
        svc.apply_tray_locale("ja").unwrap();
        tray_rx.changed().await.unwrap();
        assert_eq!(svc.tray_locale().as_deref(), Some("ja"));
        assert_eq!(svc.get_locale(), None);

        svc.set_locale("zh-TW").unwrap();
        tray_rx.changed().await.unwrap();
        assert_eq!(svc.tray_locale().as_deref(), Some("zh-TW"));
        assert_eq!(svc.get_locale().as_deref(), Some("zh-TW"));

        // Skipped update version persists through ProfileService.
        assert_eq!(svc.skipped_update_version(), None);
        svc.set_skipped_update_version(Some("0.4.0".into()))
            .unwrap();
        assert_eq!(svc.skipped_update_version().as_deref(), Some("0.4.0"));
        svc.set_skipped_update_version(None).unwrap();
        assert_eq!(svc.skipped_update_version(), None);

        svc.shutdown();
    }
}
