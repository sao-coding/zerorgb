//! Turns lighting and device displays off via the runtime override layer when display sleep or
//! session lock triggers, and clears those overrides on restore without modifying `state.json`.

use std::sync::Mutex;
use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::{DisplayMode, DisplayState};
use zerorgb_core::lighting::LightingMode;
use zerorgb_runtime::Runtime;

struct PowerSnapshot {
    zones: Vec<(DeviceId, String)>,
    lighting_overrides: Vec<(DeviceId, String, LightingMode)>,
    displays: Vec<(DeviceId, String)>,
    display_overrides: Vec<(DeviceId, String, DisplayState)>,
}

/// Owns the transient override snapshot for power-off / restore transitions.
pub struct DisplayPowerLighting {
    rt: std::sync::Arc<Runtime>,
    saved: Mutex<Option<PowerSnapshot>>,
}

impl DisplayPowerLighting {
    pub fn new(rt: std::sync::Arc<Runtime>) -> Self {
        Self {
            rt,
            saved: Mutex::new(None),
        }
    }

    /// Discard any saved snapshot without clearing active overrides.
    pub fn forget(&self) {
        let mut saved = self
            .saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *saved = None;
    }

    /// Snapshot active overrides on zones and non-off displays, then turn all lighting and
    /// non-off displays off using `ttl_secs: Some(0)` overrides (no-op if already off).
    pub fn turn_off(&self) {
        let mut saved = self
            .saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if saved.is_some() {
            return;
        }
        let Ok(Response::Devices(devs)) = self.rt.query(Query::Devices) else {
            return;
        };
        let mut zones = Vec::new();
        let mut lighting_overrides = Vec::new();
        let mut displays = Vec::new();
        let mut display_overrides = Vec::new();
        let mut displays_off = Vec::new();
        for d in devs {
            for (zone, st) in d.lighting {
                zones.push((d.info.id.clone(), zone.clone()));
                if st.overridden {
                    lighting_overrides.push((d.info.id.clone(), zone, st.mode));
                }
            }
            for (display, st) in d.displays {
                if !matches!(st.state.mode, DisplayMode::Off) {
                    displays.push((d.info.id.clone(), display.clone()));
                    displays_off.push((
                        d.info.id.clone(),
                        display.clone(),
                        DisplayState {
                            mode: DisplayMode::Off,
                            brightness: 0,
                            rotation: st.state.rotation,
                            hardware_layers: st.state.hardware_layers,
                        },
                    ));
                    if st.overridden {
                        display_overrides.push((d.info.id.clone(), display, st.state));
                    }
                }
            }
        }
        let zone_count = zones.len();
        let display_count = displays.len();
        let zones_off = zones.clone();
        *saved = Some(PowerSnapshot {
            zones,
            lighting_overrides,
            displays,
            display_overrides,
        });
        drop(saved);

        for (device, zone) in zones_off {
            if let Err(e) = self.rt.execute(
                Command::SetLighting {
                    target: Target::Zone { device, zone },
                    mode: LightingMode::Off,
                    ttl_secs: Some(0),
                },
                Origin::Ui,
            ) {
                tracing::warn!("power off: failed to turn off zone lighting: {e}");
            }
        }
        for (device, display, state) in displays_off {
            if let Err(e) = self.rt.execute(
                Command::SetDisplay {
                    device,
                    display,
                    state,
                    ttl_secs: Some(0),
                },
                Origin::Ui,
            ) {
                tracing::warn!("power off: failed to turn off display: {e}");
            }
        }
        tracing::info!(
            "power off: turned off lighting ({zone_count} zone(s)) and displays ({display_count})"
        );
    }

    /// Clear power-off overrides and restore any pre-existing overrides (no-op if none saved).
    pub fn restore(&self) {
        let snapshot = self
            .saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(snapshot) = snapshot else {
            return;
        };
        let zone_count = snapshot.zones.len();
        let display_count = snapshot.displays.len();
        for (device, zone) in snapshot.zones {
            if let Err(e) = self.rt.execute(
                Command::ClearOverrides {
                    target: Target::Zone { device, zone },
                },
                Origin::Ui,
            ) {
                tracing::warn!("power restore: failed to clear zone lighting override: {e}");
            }
        }
        for (device, zone, mode) in snapshot.lighting_overrides {
            if let Err(e) = self.rt.execute(
                Command::SetLighting {
                    target: Target::Zone { device, zone },
                    mode,
                    ttl_secs: Some(0),
                },
                Origin::Ui,
            ) {
                tracing::warn!("power restore: failed to restore zone override: {e}");
            }
        }
        for (device, display) in snapshot.displays {
            if let Err(e) = self.rt.execute(
                Command::ClearOverrides {
                    target: Target::Display { device, display },
                },
                Origin::Ui,
            ) {
                tracing::warn!("power restore: failed to clear display override: {e}");
            }
        }
        for (device, display, state) in snapshot.display_overrides {
            if let Err(e) = self.rt.execute(
                Command::SetDisplay {
                    device,
                    display,
                    state,
                    ttl_secs: Some(0),
                },
                Origin::Ui,
            ) {
                tracing::warn!("power restore: failed to restore display override: {e}");
            }
        }
        tracing::info!(
            "power restore: restored lighting ({zone_count} zone(s)) and displays ({display_count})"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use zerorgb_core::device::{DeviceInfo, DeviceType, FanChannelInfo, ZoneInfo, ZoneKind};
    use zerorgb_core::display::{DisplayInfo, DisplayShape, EncodedImage, ImageFormat};
    use zerorgb_core::driver::{ClaimPlan, DeviceDriver, DriverFactory, OpenedEndpoint};
    use zerorgb_core::fan::FanPolicy;
    use zerorgb_core::settings::DeviceSettings;
    use zerorgb_core::transport::{HidBackend, HidDevice, HidDeviceInfo, TransportInfo};
    use zerorgb_core::{LightingFrame, PlannedEndpoint, Rgb, PRIMARY_ROLE};
    use zerorgb_runtime::RuntimeConfig;

    const DEV_ID: &str = "community.test/disp1";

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
        brightness_log: Arc<Mutex<Vec<(String, u8)>>>,
        frame_log: Arc<Mutex<Vec<String>>>,
    }
    impl DeviceDriver for FakeDriver {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn render(&mut self, _frame: &LightingFrame) -> zerorgb_core::Result<()> {
            Ok(())
        }
        fn display_frame(
            &mut self,
            display: &str,
            _image: &EncodedImage,
        ) -> zerorgb_core::Result<()> {
            self.frame_log.lock().unwrap().push(display.to_owned());
            Ok(())
        }
        fn set_display_brightness(
            &mut self,
            display: &str,
            percent: u8,
        ) -> zerorgb_core::Result<()> {
            self.brightness_log
                .lock()
                .unwrap()
                .push((display.to_owned(), percent));
            Ok(())
        }
    }

    struct FakeFactory {
        brightness_log: Arc<Mutex<Vec<(String, u8)>>>,
        frame_log: Arc<Mutex<Vec<String>>>,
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
                    fans: vec![FanChannelInfo {
                        id: "fan0".into(),
                        name: "Fan 0".into(),
                        has_rpm: false,
                        is_pump: false,
                        min_percent: 0,
                        allow_zero: false,
                    }],
                    displays: vec![
                        DisplayInfo {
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
                        },
                        DisplayInfo {
                            id: "lcd_idle".into(),
                            name: "Idle LCD".into(),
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
                        },
                    ],
                    sensors: vec![],
                    settings: vec![],
                },
                brightness_log: Arc::clone(&self.brightness_log),
                frame_log: Arc::clone(&self.frame_log),
            }))
        }
    }

    fn start_rt(
        dir: &std::path::Path,
        brightness_log: Arc<Mutex<Vec<(String, u8)>>>,
        frame_log: Arc<Mutex<Vec<String>>>,
    ) -> Arc<Runtime> {
        let cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path: dir.join("state.json"),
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
            vec![Arc::new(FakeFactory {
                brightness_log,
                frame_log,
            })],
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

    fn current_mode(rt: &Runtime) -> LightingMode {
        let Response::Devices(devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        devs[0].lighting.get("z0").unwrap().mode.clone()
    }

    fn current_display(rt: &Runtime, id: &str) -> DisplayState {
        let Response::Devices(devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        devs[0].displays.get(id).unwrap().state.clone()
    }

    fn current_snapshot(rt: &Runtime) -> zerorgb_api::DeviceSnapshot {
        let Response::Devices(devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        devs.into_iter().next().unwrap()
    }

    fn wait_for_brightness(log: &Arc<Mutex<Vec<(String, u8)>>>, display: &str, percent: u8) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if log
                .lock()
                .unwrap()
                .iter()
                .any(|(d, p)| d == display && *p == percent)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "timed out waiting for brightness ({display}, {percent}); got {:?}",
            log.lock().unwrap()
        );
    }

    #[test]
    fn turn_off_saves_and_restore_restores_lighting_and_displays() {
        let dir = tempfile::tempdir().unwrap();
        let brightness_log = Arc::new(Mutex::new(Vec::new()));
        let frame_log = Arc::new(Mutex::new(Vec::new()));
        let rt = start_rt(
            dir.path(),
            Arc::clone(&brightness_log),
            Arc::clone(&frame_log),
        );
        let color = LightingMode::Static {
            color: Rgb::new(0x11, 0xAA, 0xFF),
        };
        let lcd_state = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x22, 0x44, 0x66),
            },
            brightness: 65,
            rotation: 90,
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
        wait_for_brightness(&brightness_log, "lcd", 65);
        brightness_log.lock().unwrap().clear();

        let lighting = DisplayPowerLighting::new(Arc::clone(&rt));
        lighting.turn_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);
        assert_eq!(current_display(&rt, "lcd").brightness, 0);
        wait_for_brightness(&brightness_log, "lcd", 0);
        // Untouched display remains untouched.
        assert!(!brightness_log
            .lock()
            .unwrap()
            .iter()
            .any(|(d, _)| d == "lcd_idle"));
        assert!(!frame_log.lock().unwrap().iter().any(|d| d == "lcd_idle"));

        // A second turn_off does not overwrite the saved non-off snapshot.
        lighting.turn_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);

        brightness_log.lock().unwrap().clear();
        lighting.restore();
        assert_eq!(current_mode(&rt), color);
        assert_eq!(current_display(&rt, "lcd"), lcd_state);
        wait_for_brightness(&brightness_log, "lcd", 65);

        // Restoring a second time is a no-op.
        brightness_log.lock().unwrap().clear();
        lighting.restore();
        assert_eq!(current_mode(&rt), color);
        assert_eq!(current_display(&rt, "lcd"), lcd_state);
        assert!(brightness_log.lock().unwrap().is_empty());

        // Forgetting after turn_off leaves lighting and displays off when restore runs.
        lighting.turn_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);
        lighting.forget();
        lighting.restore();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);

        rt.shutdown();
    }

    #[test]
    fn turn_off_leaves_user_layer_and_state_file_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let brightness_log = Arc::new(Mutex::new(Vec::new()));
        let frame_log = Arc::new(Mutex::new(Vec::new()));
        let color = LightingMode::Static {
            color: Rgb::new(0x00, 0x55, 0xFF),
        };
        let lcd_state = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x10, 0x80, 0x40),
            },
            brightness: 65,
            rotation: 90,
            hardware_layers: None,
        };

        // Persist initial user layer to state.json.
        {
            let rt = start_rt(
                dir.path(),
                Arc::clone(&brightness_log),
                Arc::clone(&frame_log),
            );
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
            rt.shutdown();
        }

        let state_path = dir.path().join("state.json");
        let saved_before = std::fs::read_to_string(&state_path).unwrap();

        let rt = start_rt(
            dir.path(),
            Arc::clone(&brightness_log),
            Arc::clone(&frame_log),
        );
        let lighting = DisplayPowerLighting::new(Arc::clone(&rt));
        lighting.turn_off();

        let snap = current_snapshot(&rt);
        assert_eq!(snap.lighting["z0"].mode, LightingMode::Off);
        assert!(snap.lighting["z0"].overridden);
        assert_eq!(snap.displays["lcd"].state.mode, DisplayMode::Off);
        assert!(snap.displays["lcd"].overridden);

        // Wait past PERSIST_DEBOUNCE (500ms) to confirm turn_off never dirtied state.json.
        std::thread::sleep(Duration::from_millis(650));
        assert_eq!(std::fs::read_to_string(&state_path).unwrap(), saved_before);

        lighting.restore();
        let snap = current_snapshot(&rt);
        assert_eq!(snap.lighting["z0"].mode, color);
        assert!(!snap.lighting["z0"].overridden);
        assert_eq!(snap.displays["lcd"].state, lcd_state);
        assert!(!snap.displays["lcd"].overridden);

        std::thread::sleep(Duration::from_millis(650));
        assert_eq!(std::fs::read_to_string(&state_path).unwrap(), saved_before);

        rt.shutdown();
        assert_eq!(std::fs::read_to_string(&state_path).unwrap(), saved_before);
    }

    #[test]
    fn user_layer_change_while_off_shows_after_restore() {
        let dir = tempfile::tempdir().unwrap();
        let brightness_log = Arc::new(Mutex::new(Vec::new()));
        let frame_log = Arc::new(Mutex::new(Vec::new()));
        let rt = start_rt(
            dir.path(),
            Arc::clone(&brightness_log),
            Arc::clone(&frame_log),
        );

        let initial_color = LightingMode::Static {
            color: Rgb::new(0x00, 0x22, 0xFF),
        };
        let initial_lcd = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x00, 0xFF, 0x22),
            },
            brightness: 80,
            rotation: 0,
            hardware_layers: None,
        };
        rt.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(DEV_ID.into()),
                    zone: "z0".into(),
                },
                mode: initial_color,
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        rt.execute(
            Command::SetDisplay {
                device: DeviceId(DEV_ID.into()),
                display: "lcd".into(),
                state: initial_lcd,
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();

        let lighting = DisplayPowerLighting::new(Arc::clone(&rt));
        lighting.turn_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);

        // User updates the persisted user layer (e.g. via CLI/HTTP) while off.
        let new_color = LightingMode::Static {
            color: Rgb::new(0xFF, 0x80, 0x00),
        };
        let new_lcd = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0xAA, 0x00, 0xFF),
            },
            brightness: 45,
            rotation: 180,
            hardware_layers: None,
        };
        rt.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(DEV_ID.into()),
                    zone: "z0".into(),
                },
                mode: new_color.clone(),
                ttl_secs: None,
            },
            Origin::Cli,
        )
        .unwrap();
        rt.execute(
            Command::SetDisplay {
                device: DeviceId(DEV_ID.into()),
                display: "lcd".into(),
                state: new_lcd.clone(),
                ttl_secs: None,
            },
            Origin::Api,
        )
        .unwrap();

        // While still locked/asleep, the power-off override keeps lighting and screen off.
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);

        // On restore, the user's new lighting and display state show through.
        lighting.restore();
        let snap = current_snapshot(&rt);
        assert_eq!(snap.lighting["z0"].mode, new_color);
        assert!(!snap.lighting["z0"].overridden);
        assert_eq!(snap.displays["lcd"].state, new_lcd);
        assert!(!snap.displays["lcd"].overridden);

        rt.shutdown();
    }

    #[test]
    fn pre_existing_override_is_preserved_across_turn_off_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let brightness_log = Arc::new(Mutex::new(Vec::new()));
        let frame_log = Arc::new(Mutex::new(Vec::new()));
        let rt = start_rt(
            dir.path(),
            Arc::clone(&brightness_log),
            Arc::clone(&frame_log),
        );

        let user_color = LightingMode::Static {
            color: Rgb::new(0x00, 0x44, 0xFF),
        };
        let user_lcd = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x00, 0x99, 0x33),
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
                mode: user_color.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        rt.execute(
            Command::SetDisplay {
                device: DeviceId(DEV_ID.into()),
                display: "lcd".into(),
                state: user_lcd.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();

        let ov_color = LightingMode::Static {
            color: Rgb::new(0xFF, 0x00, 0x00),
        };
        let ov_lcd = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0xFF, 0xFF, 0x00),
            },
            brightness: 90,
            rotation: 270,
            hardware_layers: None,
        };
        let fan_override = FanPolicy::Fixed { percent: 42 };
        rt.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(DEV_ID.into()),
                    zone: "z0".into(),
                },
                mode: ov_color.clone(),
                ttl_secs: Some(60),
            },
            Origin::Api,
        )
        .unwrap();
        rt.execute(
            Command::SetDisplay {
                device: DeviceId(DEV_ID.into()),
                display: "lcd".into(),
                state: ov_lcd.clone(),
                ttl_secs: Some(60),
            },
            Origin::Api,
        )
        .unwrap();
        rt.execute(
            Command::SetFanPolicy {
                device: DeviceId(DEV_ID.into()),
                channel: "fan0".into(),
                policy: fan_override.clone(),
                ttl_secs: Some(60),
            },
            Origin::Api,
        )
        .unwrap();

        let lighting = DisplayPowerLighting::new(Arc::clone(&rt));
        lighting.turn_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        assert_eq!(current_display(&rt, "lcd").mode, DisplayMode::Off);

        lighting.restore();
        let snap = current_snapshot(&rt);
        assert_eq!(snap.lighting["z0"].mode, ov_color);
        assert!(snap.lighting["z0"].overridden);
        assert_eq!(snap.displays["lcd"].state, ov_lcd);
        assert!(snap.displays["lcd"].overridden);
        // Unrelated fan override on the same device must not be cleared.
        assert_eq!(snap.fans["fan0"].policy, fan_override);
        assert!(snap.fans["fan0"].overridden);

        // Clearing overrides afterwards reveals the untouched user layer underneath.
        rt.execute(
            Command::ClearOverrides {
                target: Target::Device {
                    device: DeviceId(DEV_ID.into()),
                },
            },
            Origin::Ui,
        )
        .unwrap();
        let snap = current_snapshot(&rt);
        assert_eq!(snap.lighting["z0"].mode, user_color);
        assert!(!snap.lighting["z0"].overridden);
        assert_eq!(snap.displays["lcd"].state, user_lcd);
        assert!(!snap.displays["lcd"].overridden);

        rt.shutdown();
    }

    #[test]
    fn restart_while_off_does_not_come_back_off() {
        let dir = tempfile::tempdir().unwrap();
        let brightness_log = Arc::new(Mutex::new(Vec::new()));
        let frame_log = Arc::new(Mutex::new(Vec::new()));
        let color = LightingMode::Static {
            color: Rgb::new(0x11, 0xCC, 0x55),
        };
        let lcd_state = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x44, 0x88, 0xFF),
            },
            brightness: 55,
            rotation: 90,
            hardware_layers: None,
        };

        {
            let rt1 = start_rt(
                dir.path(),
                Arc::clone(&brightness_log),
                Arc::clone(&frame_log),
            );
            rt1.execute(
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
            rt1.execute(
                Command::SetDisplay {
                    device: DeviceId(DEV_ID.into()),
                    display: "lcd".into(),
                    state: lcd_state.clone(),
                    ttl_secs: None,
                },
                Origin::Ui,
            )
            .unwrap();

            let lighting = DisplayPowerLighting::new(Arc::clone(&rt1));
            lighting.turn_off();
            assert_eq!(current_mode(&rt1), LightingMode::Off);
            assert_eq!(current_display(&rt1, "lcd").mode, DisplayMode::Off);

            // Simulate power loss / exit while still off without calling restore().
            rt1.shutdown();
        }

        let rt2 = start_rt(
            dir.path(),
            Arc::clone(&brightness_log),
            Arc::clone(&frame_log),
        );
        let snap = current_snapshot(&rt2);
        assert_eq!(snap.lighting["z0"].mode, color);
        assert!(!snap.lighting["z0"].overridden);
        assert_eq!(snap.displays["lcd"].state, lcd_state);
        assert!(!snap.displays["lcd"].overridden);

        rt2.shutdown();
    }
}
