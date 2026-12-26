//! Turns the lighting off when the display turns off, and restores it when the display comes back.

use std::sync::Mutex;
use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
use zerorgb_core::device::DeviceId;
use zerorgb_core::lighting::LightingMode;
use zerorgb_runtime::Runtime;

/// Owns the transient saved lighting snapshot for display-off / display-on transitions.
pub struct DisplayPowerLighting {
    rt: std::sync::Arc<Runtime>,
    saved: Mutex<Option<Vec<(DeviceId, String, LightingMode)>>>,
}

impl DisplayPowerLighting {
    pub fn new(rt: std::sync::Arc<Runtime>) -> Self {
        Self {
            rt,
            saved: Mutex::new(None),
        }
    }

    /// Discard any saved snapshot without restoring it.
    pub fn forget(&self) {
        let mut saved = self
            .saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *saved = None;
    }

    /// Snapshot current zone lighting and turn all lighting off (no-op if already off).
    pub fn display_off(&self) {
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
        let mut snapshot = Vec::new();
        for d in devs {
            for (zone, st) in d.lighting {
                snapshot.push((d.info.id.clone(), zone, st.mode));
            }
        }
        let count = snapshot.len();
        *saved = Some(snapshot);
        drop(saved);

        if let Err(e) = self.rt.execute(
            Command::SetLighting {
                target: Target::All,
                mode: LightingMode::Off,
                ttl_secs: None,
            },
            Origin::Ui,
        ) {
            tracing::warn!("display off: failed to turn off lighting: {e}");
        } else {
            tracing::info!("display off: turned off lighting ({count} zone(s))");
        }
    }

    /// Restore the previously saved zone lighting snapshot (no-op if none saved).
    pub fn display_on(&self) {
        let snapshot = self
            .saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(snapshot) = snapshot else {
            return;
        };
        let count = snapshot.len();
        for (device, zone, mode) in snapshot {
            if let Err(e) = self.rt.execute(
                Command::SetLighting {
                    target: Target::Zone { device, zone },
                    mode,
                    ttl_secs: None,
                },
                Origin::Ui,
            ) {
                tracing::warn!("display on: failed to restore zone lighting: {e}");
            }
        }
        tracing::info!("display on: restored lighting ({count} zone(s))");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use zerorgb_core::device::{DeviceInfo, DeviceType, ZoneInfo, ZoneKind};
    use zerorgb_core::driver::{ClaimPlan, DeviceDriver, DriverFactory, OpenedEndpoint};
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
    }
    impl DeviceDriver for FakeDriver {
        fn info(&self) -> &DeviceInfo {
            &self.info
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
                    displays: vec![],
                    sensors: vec![],
                    settings: vec![],
                },
            }))
        }
    }

    use zerorgb_core::settings::DeviceSettings;

    fn start_rt(dir: &std::path::Path) -> Arc<Runtime> {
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

    fn current_mode(rt: &Runtime) -> LightingMode {
        let Response::Devices(devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        devs[0].lighting.get("z0").unwrap().mode.clone()
    }

    #[test]
    fn display_off_saves_and_display_on_restores_lighting() {
        let dir = tempfile::tempdir().unwrap();
        let rt = start_rt(dir.path());
        let color = LightingMode::Static {
            color: Rgb::new(0x11, 0xAA, 0xFF),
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

        let lighting = DisplayPowerLighting::new(Arc::clone(&rt));
        lighting.display_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);

        // A second display_off does not overwrite the saved non-off snapshot.
        lighting.display_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);

        lighting.display_on();
        assert_eq!(current_mode(&rt), color);

        // Forgetting after display_off leaves lights off when display_on runs.
        lighting.display_off();
        assert_eq!(current_mode(&rt), LightingMode::Off);
        lighting.forget();
        lighting.display_on();
        assert_eq!(current_mode(&rt), LightingMode::Off);

        let _ = Mutex::new(());
        rt.shutdown();
    }
}
