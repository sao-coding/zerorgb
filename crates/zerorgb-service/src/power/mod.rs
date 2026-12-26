//! System sleep/resume, console display power, and session lock management.

mod lighting;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

use std::sync::{Arc, Mutex, PoisonError};
use zerorgb_runtime::Runtime;

pub use self::lighting::DisplayPowerLighting;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub use self::linux::{DesktopDisplayPowerWatcher, DesktopSessionLockWatcher};
pub use self::platform::{SystemDisplayPowerWatcher, SystemSessionLockWatcher};
#[cfg(all(feature = "desktop", windows))]
pub use self::windows::{DesktopDisplayPowerWatcher, DesktopSessionLockWatcher};
use crate::watchers::{DisplayPowerWatcher, SessionLockWatcher};

struct PowerState {
    lighting: DisplayPowerLighting,
    display_enabled: bool,
    display_off: bool,
    lock_enabled: bool,
    session_locked: bool,
}

impl PowerState {
    fn any_active(&self) -> bool {
        (self.display_enabled && self.display_off) || (self.lock_enabled && self.session_locked)
    }

    fn apply_transition(&mut self, was_active: bool) {
        let is_active = self.any_active();
        if !was_active && is_active {
            self.lighting.turn_off();
        } else if was_active && !is_active {
            self.lighting.restore();
        }
    }
}

/// Coordinates OS sleep/resume handling and the "lights/screens off on display sleep or session
/// lock" policies.
pub struct PowerManager {
    state: Arc<Mutex<PowerState>>,
    display_watcher: Arc<dyn DisplayPowerWatcher>,
    lock_watcher: Arc<dyn SessionLockWatcher>,
    sleep_guard: Mutex<Option<platform::SleepListenerGuard>>,
}

impl PowerManager {
    /// Start the OS sleep/resume listener and synchronize initial display-off and lock-off
    /// watching.
    pub fn start(
        rt: Arc<Runtime>,
        display_watcher: Arc<dyn DisplayPowerWatcher>,
        lock_watcher: Arc<dyn SessionLockWatcher>,
        off_on_display_sleep: bool,
        off_on_lock: bool,
    ) -> Arc<Self> {
        let sleep_guard = platform::spawn_sleep_listener(Arc::clone(&rt));
        let mgr = Arc::new(Self {
            state: Arc::new(Mutex::new(PowerState {
                lighting: DisplayPowerLighting::new(rt),
                display_enabled: false,
                display_off: false,
                lock_enabled: false,
                session_locked: false,
            })),
            display_watcher,
            lock_watcher,
            sleep_guard: Mutex::new(Some(sleep_guard)),
        });
        mgr.set_display_off_enabled(off_on_display_sleep);
        mgr.set_lock_off_enabled(off_on_lock);
        mgr
    }

    pub fn is_display_watch_available(&self) -> bool {
        self.display_watcher.is_available()
    }

    pub fn is_lock_watch_available(&self) -> bool {
        self.lock_watcher.is_available()
    }

    /// Enable or disable turning lighting and displays off when the display sleeps.
    pub fn set_display_off_enabled(&self, enabled: bool) {
        {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if st.display_enabled == enabled {
                return;
            }
            st.display_enabled = enabled;
            if !enabled {
                st.display_off = false;
                if !st.any_active() {
                    st.lighting.forget();
                }
            }
        }
        if enabled {
            let state = Arc::clone(&self.state);
            self.display_watcher.set_enabled(
                true,
                Arc::new(move |off| {
                    let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
                    if !st.display_enabled {
                        return;
                    }
                    let was_active = st.any_active();
                    st.display_off = off;
                    st.apply_transition(was_active);
                }),
            );
        } else {
            self.display_watcher.set_enabled(false, Arc::new(|_| {}));
        }
    }

    /// Enable or disable turning lighting and displays off when the session is locked.
    pub fn set_lock_off_enabled(&self, enabled: bool) {
        {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if st.lock_enabled == enabled {
                return;
            }
            st.lock_enabled = enabled;
            if !enabled {
                st.session_locked = false;
                if !st.any_active() {
                    st.lighting.forget();
                }
            }
        }
        if enabled {
            let state = Arc::clone(&self.state);
            self.lock_watcher.set_enabled(
                true,
                Arc::new(move |locked| {
                    let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
                    if !st.lock_enabled {
                        return;
                    }
                    let was_active = st.any_active();
                    st.session_locked = locked;
                    st.apply_transition(was_active);
                }),
            );
        } else {
            self.lock_watcher.set_enabled(false, Arc::new(|_| {}));
        }
    }

    pub fn shutdown(&self) {
        self.set_display_off_enabled(false);
        self.set_lock_off_enabled(false);
        drop(
            self.sleep_guard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
    use zerorgb_core::device::{DeviceId, DeviceInfo, DeviceType, ZoneInfo, ZoneKind};
    use zerorgb_core::display::{
        DisplayInfo, DisplayMode, DisplayShape, DisplayState, ImageFormat,
    };
    use zerorgb_core::driver::{ClaimPlan, DeviceDriver, DriverFactory, OpenedEndpoint};
    use zerorgb_core::lighting::LightingMode;
    use zerorgb_core::settings::DeviceSettings;
    use zerorgb_core::transport::{HidBackend, HidDevice, HidDeviceInfo, TransportInfo};
    use zerorgb_core::{LightingFrame, PlannedEndpoint, Rgb, PRIMARY_ROLE};

    const DEV_ID: &str = "community.test/power1";

    type PowerCallback = Arc<dyn Fn(bool) + Send + Sync>;

    struct MockDisplayWatcher {
        available: bool,
        callback: Mutex<Option<PowerCallback>>,
    }

    impl DisplayPowerWatcher for MockDisplayWatcher {
        fn is_available(&self) -> bool {
            self.available
        }

        fn set_enabled(&self, enabled: bool, on_change: PowerCallback) {
            let mut guard = self.callback.lock().unwrap();
            *guard = if enabled { Some(on_change) } else { None };
        }
    }

    impl MockDisplayWatcher {
        fn emit(&self, off: bool) {
            if let Some(cb) = self.callback.lock().unwrap().as_ref() {
                cb(off);
            }
        }
    }

    struct MockLockWatcher {
        available: bool,
        callback: Mutex<Option<PowerCallback>>,
    }

    impl SessionLockWatcher for MockLockWatcher {
        fn is_available(&self) -> bool {
            self.available
        }

        fn set_enabled(&self, enabled: bool, on_change: PowerCallback) {
            let mut guard = self.callback.lock().unwrap();
            *guard = if enabled { Some(on_change) } else { None };
        }
    }

    impl MockLockWatcher {
        fn emit(&self, locked: bool) {
            if let Some(cb) = self.callback.lock().unwrap().as_ref() {
                cb(locked);
            }
        }
    }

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

    struct FakeDriver {
        info: DeviceInfo,
        off_count: Arc<AtomicUsize>,
        restore_count: Arc<AtomicUsize>,
    }
    impl DeviceDriver for FakeDriver {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn render(&mut self, _frame: &LightingFrame) -> zerorgb_core::Result<()> {
            Ok(())
        }
        fn apply_hardware_mode(
            &mut self,
            _zone: &str,
            mode: &LightingMode,
        ) -> zerorgb_core::Result<bool> {
            if matches!(mode, LightingMode::Off) {
                self.off_count.fetch_add(1, Ordering::SeqCst);
            } else {
                self.restore_count.fetch_add(1, Ordering::SeqCst);
            }
            Ok(true)
        }
    }

    struct FakeFactory {
        off_count: Arc<AtomicUsize>,
        restore_count: Arc<AtomicUsize>,
    }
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
            Ok(Box::new(FakeDriver {
                info: DeviceInfo {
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
                    displays: vec![DisplayInfo {
                        id: "lcd".into(),
                        name: "LCD".into(),
                        width: 16,
                        height: 16,
                        shape: DisplayShape::default(),
                        format: ImageFormat::Rgb888,
                        max_fps: 20,
                        max_bytes: None,
                        has_brightness: true,
                        keepalive_ms: None,
                        rotation_offset: 0,
                        layers: None,
                    }],
                    sensors: vec![],
                    settings: vec![],
                },
                off_count: Arc::clone(&self.off_count),
                restore_count: Arc::clone(&self.restore_count),
            }))
        }
    }

    fn start_rt(
        dir: &std::path::Path,
        off_count: Arc<AtomicUsize>,
        restore_count: Arc<AtomicUsize>,
    ) -> Arc<Runtime> {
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
            zerorgb_runtime::RuntimeConfig {
                plugin_dirs: vec![],
                state_path: dir.join("state.json"),
                enable_hidapi: false,
                enable_usb: false,
                enable_gpu_i2c: false,
                enable_smbus_ram: false,
                enable_serial: false,
                enable_virtual_demo: false,
                ..Default::default()
            },
            vec![Arc::new(FakeBackend(vec![dev]))],
            vec![],
            vec![Arc::new(FakeFactory {
                off_count,
                restore_count,
            })],
            vec![],
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(Response::Devices(devs)) = rt.query(Query::Devices) {
                if !devs.is_empty() {
                    return rt;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("device did not appear");
    }

    fn current_zone_and_display(rt: &Runtime) -> (LightingMode, DisplayState) {
        let Response::Devices(devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        (
            devs[0].lighting.get("z0").unwrap().mode.clone(),
            devs[0].displays.get("lcd").unwrap().state.clone(),
        )
    }

    #[test]
    fn power_manager_tracks_watcher_availability_and_toggles() {
        let dir = tempfile::tempdir().unwrap();
        let rt = Runtime::start_with(
            zerorgb_runtime::RuntimeConfig {
                plugin_dirs: vec![],
                state_path: dir.path().join("state.json"),
                enable_hidapi: false,
                enable_usb: false,
                enable_gpu_i2c: false,
                enable_smbus_ram: false,
                enable_serial: false,
                enable_virtual_demo: false,
                ..Default::default()
            },
            vec![],
            vec![],
            vec![],
            vec![],
        )
        .unwrap();

        let disp_watcher = Arc::new(MockDisplayWatcher {
            available: false,
            callback: Mutex::new(None),
        });
        let lock_watcher = Arc::new(MockLockWatcher {
            available: true,
            callback: Mutex::new(None),
        });
        let mgr = PowerManager::start(
            Arc::clone(&rt),
            Arc::clone(&disp_watcher) as Arc<dyn DisplayPowerWatcher>,
            Arc::clone(&lock_watcher) as Arc<dyn SessionLockWatcher>,
            false,
            false,
        );
        assert!(!mgr.is_display_watch_available());
        assert!(mgr.is_lock_watch_available());
        assert!(disp_watcher.callback.lock().unwrap().is_none());
        assert!(lock_watcher.callback.lock().unwrap().is_none());

        mgr.set_display_off_enabled(true);
        mgr.set_lock_off_enabled(true);
        assert!(disp_watcher.callback.lock().unwrap().is_some());
        assert!(lock_watcher.callback.lock().unwrap().is_some());

        mgr.shutdown();
        assert!(disp_watcher.callback.lock().unwrap().is_none());
        assert!(lock_watcher.callback.lock().unwrap().is_none());
        rt.shutdown();
    }

    #[test]
    fn display_off_and_session_lock_compose_without_double_restore() {
        let dir = tempfile::tempdir().unwrap();
        let off_count = Arc::new(AtomicUsize::new(0));
        let restore_count = Arc::new(AtomicUsize::new(0));
        let rt = start_rt(
            dir.path(),
            Arc::clone(&off_count),
            Arc::clone(&restore_count),
        );
        let color = LightingMode::Static {
            color: Rgb::new(0x11, 0xAA, 0xFF),
        };
        let lcd_state = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x33, 0x66, 0x99),
            },
            brightness: 70,
            rotation: 0,
            hardware_layers: None,
        };
        rt.execute(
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
        rt.execute(
            Command::SetDisplay {
                device: DeviceId(DEV_ID.into()),
                display: "lcd".into(),
                state: lcd_state.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();

        // Wait for initial SetLighting to reach the driver before counting restores.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while restore_count.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let disp_watcher = Arc::new(MockDisplayWatcher {
            available: true,
            callback: Mutex::new(None),
        });
        let lock_watcher = Arc::new(MockLockWatcher {
            available: true,
            callback: Mutex::new(None),
        });
        let mgr = PowerManager::start(
            Arc::clone(&rt),
            Arc::clone(&disp_watcher) as Arc<dyn DisplayPowerWatcher>,
            Arc::clone(&lock_watcher) as Arc<dyn SessionLockWatcher>,
            true,
            true,
        );

        // 1. Lock -> turns off lighting and display.
        off_count.store(0, Ordering::SeqCst);
        lock_watcher.emit(true);
        let (z, d) = current_zone_and_display(&rt);
        assert_eq!(z, LightingMode::Off);
        assert_eq!(d.mode, DisplayMode::Off);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while off_count.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(off_count.load(Ordering::SeqCst) >= 1);

        // 2. Display turns off while locked -> stays off.
        disp_watcher.emit(true);
        let (z, d) = current_zone_and_display(&rt);
        assert_eq!(z, LightingMode::Off);
        assert_eq!(d.mode, DisplayMode::Off);

        // 3. Display turns back on while still locked -> MUST stay off!
        disp_watcher.emit(false);
        let (z, d) = current_zone_and_display(&rt);
        assert_eq!(z, LightingMode::Off);
        assert_eq!(d.mode, DisplayMode::Off);

        // 4. Session unlocks -> neither holds anymore -> restores once.
        restore_count.store(0, Ordering::SeqCst);
        lock_watcher.emit(false);
        let (z, d) = current_zone_and_display(&rt);
        assert_eq!(z, color);
        assert_eq!(d, lcd_state);

        // Extra unlock / display-on does not restore again.
        lock_watcher.emit(false);
        disp_watcher.emit(false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while restore_count.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(restore_count.load(Ordering::SeqCst), 1);

        // 5. Reverse order: display off first, then lock; unlock while display off stays off;
        //    display on restores. Also disabling display-off while locked keeps snapshot for unlock.
        disp_watcher.emit(true);
        lock_watcher.emit(true);
        assert_eq!(current_zone_and_display(&rt).0, LightingMode::Off);

        mgr.set_display_off_enabled(false);
        assert_eq!(current_zone_and_display(&rt).0, LightingMode::Off);

        lock_watcher.emit(false);
        let (z, d) = current_zone_and_display(&rt);
        assert_eq!(z, color);
        assert_eq!(d, lcd_state);

        mgr.shutdown();
        rt.shutdown();
    }
}
