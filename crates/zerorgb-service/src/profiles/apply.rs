//! Applies profiles to the runtime and synchronizes live events back into [`ProfileStore`].

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::{CanvasLayerKind, DisplayMode};
use zerorgb_runtime::Runtime;

use super::store::ProfileStore;
use super::types::{DeviceProfile, Profile};
use crate::auto_profile::AutoProfileManager;

/// Resolve a relative `"assets/..."` reference inside `base_dir` (`AppPaths::canvases_dir`).
fn resolve_canvas_asset_path_in(raw: &str, base_dir: &Path) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return None;
    }
    let mut comps = rel.components();
    if !matches!(comps.next(), Some(Component::Normal(c)) if c == "assets") {
        return None;
    }
    if comps.any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(base_dir.join(rel))
}

/// Resolve any managed `"assets/..."` references in `mode` against `canvases_dir`.
pub fn resolve_mode_asset_paths(canvases_dir: &Path, mode: &mut DisplayMode) {
    if let DisplayMode::Canvas {
        background, layers, ..
    } = mode
    {
        if let Some(bg) = background.as_mut() {
            if let Some(p) = resolve_canvas_asset_path_in(bg, canvases_dir) {
                *bg = p.to_string_lossy().into_owned();
            }
        }
        for layer in layers {
            if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
                if let Some(p) = resolve_canvas_asset_path_in(path, canvases_dir) {
                    *path = p.to_string_lossy().into_owned();
                }
            }
        }
    }
}

fn apply_device_profile(rt: &Runtime, profile_name: &str, dp: &DeviceProfile, canvases_dir: &Path) {
    let run = |cmd: Command| {
        if let Err(e) = rt.execute(cmd, Origin::Ui) {
            tracing::warn!("profile {:?}: command failed: {e}", profile_name);
        }
    };
    let device = dp.device.clone();
    // Settings first: a change recreates the driver, the runtime keeps the other state.
    if !dp.settings.is_empty() {
        run(Command::SetDeviceSettings {
            device: device.clone(),
            values: dp.settings.clone(),
            reset: vec![],
        });
    }
    for (zone, mode) in &dp.lighting {
        run(Command::SetLighting {
            target: Target::Zone {
                device: device.clone(),
                zone: zone.clone(),
            },
            mode: mode.clone(),
            ttl_secs: None,
        });
    }
    for (channel, policy) in &dp.fans {
        run(Command::SetFanPolicy {
            device: device.clone(),
            channel: channel.clone(),
            policy: policy.clone(),
            ttl_secs: None,
        });
    }
    for (display, state) in &dp.displays {
        let mut resolved = state.clone();
        resolve_mode_asset_paths(canvases_dir, &mut resolved.mode);
        run(Command::SetDisplay {
            device: device.clone(),
            display: display.clone(),
            state: resolved,
            ttl_secs: None,
        });
    }
    run(Command::SetColorCorrection {
        device: device.clone(),
        correction: dp.color_correction,
    });
    run(Command::SetZoneFlip {
        device,
        flip: dp.flip,
    });
}

/// Apply a profile via commands (user layer, no TTL). Absent devices are skipped; individual
/// failures are logged and do not abort the rest. Returns the devices that were touched.
pub fn apply(rt: &Runtime, profile: &Profile, canvases_dir: &Path) -> Vec<DeviceId> {
    let present: Vec<DeviceId> = match rt.query(Query::Devices) {
        Ok(Response::Devices(d)) => d.into_iter().map(|s| s.info.id).collect(),
        _ => vec![],
    };
    let mut touched = Vec::new();
    for dp in &profile.devices {
        if !present.contains(&dp.device) {
            tracing::warn!(
                "profile {:?}: device {} not present, skipped",
                profile.name,
                dp.device
            );
            continue;
        }
        apply_device_profile(rt, &profile.name, dp, canvases_dir);
        touched.push(dp.device.clone());
    }
    touched
}

/// Apply only the entry for `device_id` in `profile`, used when a device enumerates after startup.
pub fn apply_device(
    rt: &Runtime,
    profile: &Profile,
    device_id: &DeviceId,
    canvases_dir: &Path,
) -> bool {
    let Some(dp) = profile.devices.iter().find(|d| &d.device == device_id) else {
        return false;
    };
    apply_device_profile(rt, &profile.name, dp, canvases_dir);
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventSyncOutcome {
    None,
    ProfilesChanged { schedule_autosave: bool },
}

/// Handle a runtime event for profile synchronization:
/// - On `DeviceAdded`: either seed live state during one-time migration / for unseen devices,
///   or apply the active profile's entry for that device (logging at info).
/// - On `StateChanged` (outside `apply_depth` guards): defer-upsert into the active profile.
pub fn handle_runtime_event(
    rt: &Runtime,
    profiles: &ProfileStore,
    auto_profile: &AutoProfileManager,
    apply_depth: &AtomicUsize,
    canvases_dir: &Path,
    ev: &zerorgb_api::Event,
) -> (EventSyncOutcome, Option<DeviceId>) {
    let target_id = auto_profile
        .current_applied_id()
        .or_else(|| profiles.active());
    let Some(active_id) = target_id else {
        return (EventSyncOutcome::None, None);
    };

    match ev {
        zerorgb_api::Event::DeviceAdded(snap) => {
            if profiles.needs_seed_from_live() {
                if profiles
                    .seed_active_from_live(vec![DeviceProfile::from_snapshot(snap)])
                    .is_ok()
                {
                    tracing::info!(
                        "migration: seeded device {} into active profile {:?}",
                        snap.info.id,
                        active_id
                    );
                    return (
                        EventSyncOutcome::ProfilesChanged {
                            schedule_autosave: false,
                        },
                        None,
                    );
                }
            } else if !profiles.has_device(&active_id, &snap.info.id) {
                if let Ok(true) =
                    profiles.upsert_device(&active_id, DeviceProfile::from_snapshot(snap))
                {
                    tracing::info!(
                        "captured new device {} into active profile {:?}",
                        snap.info.id,
                        active_id
                    );
                    return (
                        EventSyncOutcome::ProfilesChanged {
                            schedule_autosave: false,
                        },
                        None,
                    );
                }
            } else if let Ok(profile) = profiles.get(&active_id) {
                apply_depth.fetch_add(1, Ordering::Acquire);
                let applied = apply_device(rt, &profile, &snap.info.id, canvases_dir);
                apply_depth.fetch_sub(1, Ordering::Release);
                if applied {
                    tracing::info!(
                        "applied active profile {:?} to added device {}",
                        profile.name,
                        snap.info.id
                    );
                    return (EventSyncOutcome::None, Some(snap.info.id.clone()));
                }
            }
            (EventSyncOutcome::None, None)
        }
        zerorgb_api::Event::StateChanged(snap) => {
            if apply_depth.load(Ordering::Acquire) == 0
                && profiles.upsert_device_deferred(&active_id, DeviceProfile::from_snapshot(snap))
            {
                return (
                    EventSyncOutcome::ProfilesChanged {
                        schedule_autosave: true,
                    },
                    None,
                );
            }
            (EventSyncOutcome::None, None)
        }
        _ => (EventSyncOutcome::None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::store::{DEFAULT_PROFILE_ID, PROFILES_AUTOSAVE_VERSION};
    use crate::profiles::types::{ConfigFile, PROFILE_FORMAT, VERSION};
    use crate::secrets::{MemorySecretStore, SecretStore};
    use crate::watchers::NoopForegroundWatcher;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use zerorgb_core::device::{DeviceInfo, DeviceType, ZoneInfo, ZoneKind};
    use zerorgb_core::display::{
        CanvasLayer, CanvasLayerKind, DisplayInfo, DisplayMode, DisplayShape, DisplayState,
        FitMode, ImageFormat,
    };
    use zerorgb_core::driver::{ClaimPlan, DeviceDriver, DriverFactory, OpenedEndpoint};
    use zerorgb_core::lighting::{EffectParams, LightingMode};
    use zerorgb_core::settings::DeviceSettings;
    use zerorgb_core::transport::{HidBackend, HidDevice, HidDeviceInfo, TransportInfo};
    use zerorgb_core::{LightingFrame, PlannedEndpoint, Rgb, PRIMARY_ROLE};
    use zerorgb_runtime::RuntimeConfig;

    const AURA_ID: &str = "community.asus-aura/9876543210";

    fn mem_secrets() -> Arc<dyn SecretStore> {
        Arc::new(MemorySecretStore::new())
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

    struct FakeHidBackend {
        devices: Vec<HidDeviceInfo>,
    }

    impl HidBackend for FakeHidBackend {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn enumerate(&self) -> zerorgb_core::Result<Vec<HidDeviceInfo>> {
            Ok(self.devices.clone())
        }

        fn open(&self, info: &HidDeviceInfo) -> zerorgb_core::Result<Box<dyn HidDevice>> {
            Ok(Box::new(FakeHid(info.clone())))
        }
    }

    struct FakeAuraDriver {
        info: DeviceInfo,
        applied: Arc<Mutex<Vec<(String, LightingMode)>>>,
    }

    impl DeviceDriver for FakeAuraDriver {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }

        fn render(&mut self, _frame: &LightingFrame) -> zerorgb_core::Result<()> {
            Ok(())
        }

        fn apply_hardware_mode(
            &mut self,
            zone: &str,
            mode: &LightingMode,
        ) -> zerorgb_core::Result<bool> {
            self.applied
                .lock()
                .unwrap()
                .push((zone.to_owned(), mode.clone()));
            Ok(matches!(
                mode,
                LightingMode::Off | LightingMode::Static { .. }
            ))
        }
    }

    struct FakeAuraFactory {
        applied: Arc<Mutex<Vec<(String, LightingMode)>>>,
    }

    impl DriverFactory for FakeAuraFactory {
        fn id(&self) -> &'static str {
            "community.asus-aura"
        }

        fn matches(&self, primary: &TransportInfo) -> bool {
            matches!(primary, TransportInfo::Hid(d) if d.vendor_id == 0x0B05)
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
            DeviceId(AURA_ID.into())
        }

        fn create(
            &self,
            _endpoints: Vec<OpenedEndpoint>,
            _settings: &DeviceSettings,
        ) -> zerorgb_core::Result<Box<dyn DeviceDriver>> {
            Ok(Box::new(FakeAuraDriver {
                info: DeviceInfo {
                    id: DeviceId(AURA_ID.into()),
                    plugin_id: "community.asus-aura".into(),
                    name: "ASUS Aura Mainboard".into(),
                    vendor: "ASUS".into(),
                    device_type: Some(DeviceType::Motherboard),
                    max_fps: 30,
                    zones: vec![
                        ZoneInfo {
                            id: "argb0".into(),
                            name: "ARGB Header 1".into(),
                            led_count: 60,
                            kind: ZoneKind::Linear,
                            hardware_effects: vec![],
                            animation_upload: None,
                            realtime_whole: false,
                            led_info: vec![],
                            group: None,
                            positions: None,
                        },
                        ZoneInfo {
                            id: "argb1".into(),
                            name: "ARGB Header 2".into(),
                            led_count: 60,
                            kind: ZoneKind::Linear,
                            hardware_effects: vec![],
                            animation_upload: None,
                            realtime_whole: false,
                            led_info: vec![],
                            group: None,
                            positions: None,
                        },
                    ],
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
                applied: Arc::clone(&self.applied),
            }))
        }
    }

    fn aura_hid_descriptor() -> HidDeviceInfo {
        HidDeviceInfo {
            path: "hid://aura-test".into(),
            vendor_id: 0x0B05,
            product_id: 0x19AF,
            usage_page: 0xFF72,
            usage: 0x00A1,
            interface_number: 0,
            serial_number: Some("9876543210".into()),
            manufacturer: Some("ASUS".into()),
            product: Some("AURA LED Controller".into()),
        }
    }

    fn start_test_runtime(
        state_path: std::path::PathBuf,
        applied: Arc<Mutex<Vec<(String, LightingMode)>>>,
    ) -> Arc<Runtime> {
        let cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path,
            enable_hidapi: false,
            enable_usb: false,
            enable_gpu_i2c: false,
            enable_smbus_ram: false,
            enable_serial: false,
            enable_virtual_demo: false,
            ..Default::default()
        };
        let backend: Arc<dyn HidBackend> = Arc::new(FakeHidBackend {
            devices: vec![aura_hid_descriptor()],
        });
        let factory: Arc<dyn DriverFactory> = Arc::new(FakeAuraFactory { applied });
        let rt = Runtime::start_with(cfg, vec![backend], vec![], vec![factory], vec![]).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Response::Devices(devs)) = rt.query(Query::Devices) {
                if devs.iter().any(|d| d.info.id.as_str() == AURA_ID) {
                    return rt;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("test device did not appear");
    }

    #[test]
    fn resolves_managed_canvas_asset_paths_and_rejects_traversal() {
        let base = Path::new("/data/zerorgb/canvases");
        let mut mode = DisplayMode::Canvas {
            background_color: Rgb::new(0, 0, 0),
            background: Some("assets/picked/abc/bg.png".into()),
            layers: vec![
                CanvasLayer {
                    id: "img1".into(),
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                    kind: CanvasLayerKind::Image {
                        path: r"assets\c1\pic.png".into(),
                        fit: FitMode::Cover,
                    },
                },
                CanvasLayer {
                    id: "bad".into(),
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    rotation: 0.0,
                    opacity: 1.0,
                    visible: true,
                    locked: false,
                    kind: CanvasLayerKind::Image {
                        path: "assets/../secret.png".into(),
                        fit: FitMode::Cover,
                    },
                },
            ],
        };
        resolve_mode_asset_paths(base, &mut mode);
        let DisplayMode::Canvas {
            background, layers, ..
        } = mode
        else {
            unreachable!();
        };
        assert_eq!(
            background.as_deref(),
            Some(
                base.join("assets/picked/abc/bg.png")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        let CanvasLayerKind::Image { path: ok_path, .. } = &layers[0].kind else {
            unreachable!();
        };
        assert_eq!(
            ok_path,
            base.join("assets/c1/pic.png").to_string_lossy().as_ref()
        );
        let CanvasLayerKind::Image { path: bad_path, .. } = &layers[1].kind else {
            unreachable!();
        };
        assert_eq!(bad_path, "assets/../secret.png");
    }

    #[test]
    fn user_state_survives_restart_even_when_active_profile_has_default_color() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state.json");
        let config_path = dir.path().join("config.json");
        let canvases_dir = dir.path().join("canvases");

        // 1. Seed a profile ("Default") with static #0080ff on argb0 and mark it active,
        //    matching the real user config where an active profile still holds an older snapshot.
        let store = ProfileStore::load(Some(config_path.clone()), mem_secrets());
        let mut default_lighting = BTreeMap::new();
        default_lighting.insert(
            "argb0".to_owned(),
            LightingMode::Static {
                color: Rgb::new(0x00, 0x80, 0xFF),
            },
        );
        let default_meta = store
            .save(
                "Default".into(),
                None,
                vec![DeviceProfile {
                    device: DeviceId(AURA_ID.into()),
                    lighting: default_lighting,
                    fans: BTreeMap::new(),
                    displays: BTreeMap::new(),
                    settings: BTreeMap::new(),
                    color_correction: Default::default(),
                    flip: Default::default(),
                }],
            )
            .unwrap();
        store.set_active(Some(default_meta.id.clone())).unwrap();

        // 2. Session 1: start runtime, apply the profile, then change Aura Mainboard to a
        //    different per-zone effect/color/brightness and stop (simulating app close).
        let applied_1 = Arc::new(Mutex::new(Vec::new()));
        let rt1 = start_test_runtime(state_path.clone(), Arc::clone(&applied_1));
        let profile = store.get(&default_meta.id).unwrap();
        apply(&rt1, &profile, &canvases_dir);

        let user_argb0 = LightingMode::Effect {
            effect: "rainbow_wave".into(),
            params: EffectParams {
                speed: 75,
                smoothness: 10,
                brightness: 60,
                reverse: false,
                colors: vec![Rgb::new(0xFF, 0x00, 0x40)],
                values: BTreeMap::new(),
            },
        };
        let user_argb1 = LightingMode::Static {
            color: Rgb::new(0x11, 0xCC, 0x33),
        };
        rt1.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(AURA_ID.into()),
                    zone: "argb0".into(),
                },
                mode: user_argb0.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        rt1.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(AURA_ID.into()),
                    zone: "argb1".into(),
                },
                mode: user_argb1.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        rt1.shutdown();

        // 3. Session 2: reload config.json (active_profile is still "p_default") and restart
        //    runtime on the same state.json. The saved user state must be restored, not #0080ff.
        let reloaded_store = ProfileStore::load(Some(config_path), mem_secrets());
        assert_eq!(
            reloaded_store.active().as_deref(),
            Some(default_meta.id.as_str())
        );

        let applied_2 = Arc::new(Mutex::new(Vec::new()));
        let rt2 = start_test_runtime(state_path, Arc::clone(&applied_2));

        let Response::Devices(devs) = rt2.query(Query::Devices).unwrap() else {
            panic!("expected devices response");
        };
        let aura = devs
            .iter()
            .find(|d| d.info.id.as_str() == AURA_ID)
            .expect("aura device present after restart");
        assert_eq!(aura.lighting.get("argb0").unwrap().mode, user_argb0);
        assert_eq!(aura.lighting.get("argb1").unwrap().mode, user_argb1);

        // Also confirm the driver itself never received static #0080ff on startup.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if applied_2
                .lock()
                .unwrap()
                .iter()
                .any(|(z, m)| z == "argb1" && m == &user_argb1)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let calls = applied_2.lock().unwrap();
        assert!(
            !calls.iter().any(|(z, m)| {
                z == "argb0"
                    && matches!(m, LightingMode::Static { color } if *color == Rgb::new(0x00, 0x80, 0xFF))
            }),
            "startup must not overwrite saved state with active profile's #0080ff: {calls:?}"
        );
        assert!(
            calls.iter().any(|(z, m)| z == "argb1" && m == &user_argb1),
            "driver should receive restored argb1 state: {calls:?}"
        );

        drop(calls);
        rt2.shutdown();
    }

    #[test]
    fn auto_save_switch_apply_and_hotplug_cover_effects_zones_brightness_and_screens() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state.json");
        let config_path = dir.path().join("config.json");
        let canvases_dir = dir.path().join("canvases");

        let store = ProfileStore::load(Some(config_path.clone()), mem_secrets());
        assert_eq!(store.active().as_deref(), Some(DEFAULT_PROFILE_ID));

        let applied_1 = Arc::new(Mutex::new(Vec::new()));
        let rt1 = start_test_runtime(state_path.clone(), Arc::clone(&applied_1));

        // Edit effects, per-zone colors, brightness, and screen in Default and auto-save.
        let fx_argb0 = LightingMode::Effect {
            effect: "rainbow_wave".into(),
            params: EffectParams {
                speed: 80,
                smoothness: 12,
                brightness: 45,
                reverse: true,
                colors: vec![Rgb::new(0xFF, 0x22, 0x00)],
                values: BTreeMap::new(),
            },
        };
        let static_argb1 = LightingMode::Static {
            color: Rgb::new(0x22, 0xDD, 0x88),
        };
        let screen_state = DisplayState {
            mode: DisplayMode::Color {
                color: Rgb::new(0x10, 0x20, 0x30),
            },
            brightness: 55,
            rotation: 90,
            hardware_layers: None,
        };
        rt1.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(AURA_ID.into()),
                    zone: "argb0".into(),
                },
                mode: fx_argb0.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        rt1.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(AURA_ID.into()),
                    zone: "argb1".into(),
                },
                mode: static_argb1.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        rt1.execute(
            Command::SetDisplay {
                device: DeviceId(AURA_ID.into()),
                display: "lcd".into(),
                state: screen_state.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();

        let captured = crate::profiles::capture::capture(&rt1).unwrap();
        for dp in captured {
            store.upsert_device(DEFAULT_PROFILE_ID, dp).unwrap();
        }

        // Save as new profile ("Gaming"), which becomes active, then modify argb1 to another color.
        let gaming_meta = store
            .save(
                "Gaming".into(),
                None,
                crate::profiles::capture::capture(&rt1).unwrap(),
            )
            .unwrap();
        assert_eq!(store.active().as_deref(), Some(gaming_meta.id.as_str()));

        let gaming_argb1 = LightingMode::Static {
            color: Rgb::new(0xAA, 0x00, 0xFF),
        };
        rt1.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(AURA_ID.into()),
                    zone: "argb1".into(),
                },
                mode: gaming_argb1.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        for dp in crate::profiles::capture::capture(&rt1).unwrap() {
            store.upsert_device(&gaming_meta.id, dp).unwrap();
        }

        // Switch back to Default and verify apply() updates all zones, brightness, and screen.
        let default_profile = store.get(DEFAULT_PROFILE_ID).unwrap();
        store.set_active(Some(DEFAULT_PROFILE_ID.into())).unwrap();
        let touched = apply(&rt1, &default_profile, &canvases_dir);
        assert_eq!(touched, vec![DeviceId(AURA_ID.into())]);

        let Response::Devices(devs) = rt1.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        let aura = devs.iter().find(|d| d.info.id.as_str() == AURA_ID).unwrap();
        assert_eq!(aura.lighting.get("argb0").unwrap().mode, fx_argb0);
        assert_eq!(aura.lighting.get("argb1").unwrap().mode, static_argb1);
        assert_eq!(aura.displays.get("lcd").unwrap().state, screen_state);
        rt1.shutdown();

        // Switch to Gaming in config, restart runtime, and verify hot-plug apply_device() applies Gaming.
        let reloaded = ProfileStore::load(Some(config_path), mem_secrets());
        reloaded.set_active(Some(gaming_meta.id.clone())).unwrap();
        let gaming_profile = reloaded.get(&gaming_meta.id).unwrap();

        let applied_2 = Arc::new(Mutex::new(Vec::new()));
        let rt2 = start_test_runtime(state_path, Arc::clone(&applied_2));
        assert!(apply_device(
            &rt2,
            &gaming_profile,
            &DeviceId(AURA_ID.into()),
            &canvases_dir,
        ));

        let Response::Devices(devs2) = rt2.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        let aura2 = devs2
            .iter()
            .find(|d| d.info.id.as_str() == AURA_ID)
            .unwrap();
        assert_eq!(aura2.lighting.get("argb1").unwrap().mode, gaming_argb1);
        rt2.shutdown();
    }

    #[test]
    fn migration_with_stale_default_profile_preserves_live_state_and_updates_profile() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state.json");
        let config_path = dir.path().join("config.json");
        let canvases_dir = dir.path().join("canvases");

        // 1. Seed state.json with the user's real live state (rainbow_wave), different from #0080ff.
        let live_argb0 = LightingMode::Effect {
            effect: "rainbow_wave".into(),
            params: EffectParams {
                speed: 65,
                smoothness: 9,
                brightness: 70,
                reverse: false,
                colors: vec![Rgb::new(0xFF, 0x00, 0x40)],
                values: BTreeMap::new(),
            },
        };
        let rt_seed = start_test_runtime(state_path.clone(), Arc::new(Mutex::new(Vec::new())));
        rt_seed
            .execute(
                Command::SetLighting {
                    target: Target::Zone {
                        device: DeviceId(AURA_ID.into()),
                        zone: "argb0".into(),
                    },
                    mode: live_argb0.clone(),
                    ttl_secs: None,
                },
                Origin::Ui,
            )
            .unwrap();
        rt_seed.shutdown();

        // 2. Write a pre-migration config.json with an existing stale p_default (#0080ff)
        //    plus an absent offline device, and NO profiles_autosave marker.
        let mut stale_lighting = BTreeMap::new();
        stale_lighting.insert(
            "argb0".to_owned(),
            LightingMode::Static {
                color: Rgb::new(0x00, 0x80, 0xFF),
            },
        );
        let cfg = ConfigFile {
            active_profile: Some(DEFAULT_PROFILE_ID.into()),
            profiles: vec![Profile {
                format: PROFILE_FORMAT.into(),
                version: VERSION,
                id: DEFAULT_PROFILE_ID.into(),
                name: "Default".into(),
                updated_at: 1000,
                devices: vec![
                    DeviceProfile {
                        device: DeviceId(AURA_ID.into()),
                        lighting: stale_lighting,
                        fans: BTreeMap::new(),
                        displays: BTreeMap::new(),
                        settings: BTreeMap::new(),
                        color_correction: Default::default(),
                        flip: Default::default(),
                    },
                    DeviceProfile {
                        device: DeviceId("community.other/offline1".into()),
                        lighting: BTreeMap::new(),
                        fans: BTreeMap::new(),
                        displays: BTreeMap::new(),
                        settings: BTreeMap::new(),
                        color_correction: Default::default(),
                        flip: Default::default(),
                    },
                ],
            }],
            profiles_autosave: None,
            ..ConfigFile::default()
        };
        std::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();

        // 3. First start of the new build: needs_seed_from_live() is true even though p_default exists.
        let store = ProfileStore::load(Some(config_path.clone()), mem_secrets());
        assert!(store.needs_seed_from_live());

        let applied_1 = Arc::new(Mutex::new(Vec::new()));
        let rt1 = start_test_runtime(state_path.clone(), Arc::clone(&applied_1));
        // Migration path: do NOT apply stale p_default; instead merge live state into p_default.
        let live_devices = crate::profiles::capture::capture(&rt1).unwrap();
        store.seed_active_from_live(live_devices).unwrap();

        let Response::Devices(devs) = rt1.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        let aura = devs.iter().find(|d| d.info.id.as_str() == AURA_ID).unwrap();
        assert_eq!(aura.lighting.get("argb0").unwrap().mode, live_argb0);
        assert!(
            !applied_1.lock().unwrap().iter().any(|(z, m)| {
                z == "argb0"
                    && matches!(m, LightingMode::Static { color } if *color == Rgb::new(0x00, 0x80, 0xFF))
            }),
            "migration start must never apply stale #0080ff"
        );

        // p_default now has live_argb0 AND still keeps the absent offline device.
        let updated_default = store.get(DEFAULT_PROFILE_ID).unwrap();
        assert_eq!(
            updated_default
                .devices
                .iter()
                .find(|d| d.device.as_str() == AURA_ID)
                .unwrap()
                .lighting
                .get("argb0"),
            Some(&live_argb0)
        );
        assert!(updated_default
            .devices
            .iter()
            .any(|d| d.device.as_str() == "community.other/offline1"));
        rt1.shutdown();

        // 4. Second start: marker is now set, so needs_seed_from_live() is false and startup applies live_argb0.
        let store2 = ProfileStore::load(Some(config_path), mem_secrets());
        assert!(!store2.needs_seed_from_live());
        let rt2 = start_test_runtime(state_path, Arc::new(Mutex::new(Vec::new())));
        let p2 = store2.get(DEFAULT_PROFILE_ID).unwrap();
        apply(&rt2, &p2, &canvases_dir);
        let Response::Devices(devs2) = rt2.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        let aura2 = devs2
            .iter()
            .find(|d| d.info.id.as_str() == AURA_ID)
            .unwrap();
        assert_eq!(aura2.lighting.get("argb0").unwrap().mode, live_argb0);
        rt2.shutdown();
    }

    #[test]
    fn delayed_device_arrival_applies_active_profile_without_autosave_clobber() {
        struct DynamicHidBackend {
            devices: Arc<Mutex<Vec<HidDeviceInfo>>>,
        }
        impl HidBackend for DynamicHidBackend {
            fn name(&self) -> &'static str {
                "dynamic-fake"
            }
            fn enumerate(&self) -> zerorgb_core::Result<Vec<HidDeviceInfo>> {
                Ok(self.devices.lock().unwrap().clone())
            }
            fn open(&self, info: &HidDeviceInfo) -> zerorgb_core::Result<Box<dyn HidDevice>> {
                Ok(Box::new(FakeHid(info.clone())))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state.json");
        let config_path = dir.path().join("config.json");
        let canvases_dir = dir.path().join("canvases");

        // 1. Seed state.json with an older pre-apply state (#0080ff).
        let rt_seed = start_test_runtime(state_path.clone(), Arc::new(Mutex::new(Vec::new())));
        rt_seed
            .execute(
                Command::SetLighting {
                    target: Target::Zone {
                        device: DeviceId(AURA_ID.into()),
                        zone: "argb0".into(),
                    },
                    mode: LightingMode::Static {
                        color: Rgb::new(0x00, 0x80, 0xFF),
                    },
                    ttl_secs: None,
                },
                Origin::Ui,
            )
            .unwrap();
        rt_seed.shutdown();

        // 2. Write config.json with active profile "test" (#ff0040) and migration already done.
        let profile_color = LightingMode::Static {
            color: Rgb::new(0xFF, 0x00, 0x40),
        };
        let mut test_lighting = BTreeMap::new();
        test_lighting.insert("argb0".to_owned(), profile_color.clone());
        let cfg = ConfigFile {
            active_profile: Some("p_test".into()),
            profiles: vec![Profile {
                format: PROFILE_FORMAT.into(),
                version: VERSION,
                id: "p_test".into(),
                name: "test".into(),
                updated_at: 1000,
                devices: vec![DeviceProfile {
                    device: DeviceId(AURA_ID.into()),
                    lighting: test_lighting,
                    fans: BTreeMap::new(),
                    displays: BTreeMap::new(),
                    settings: BTreeMap::new(),
                    color_correction: Default::default(),
                    flip: Default::default(),
                }],
            }],
            profiles_autosave: Some(PROFILES_AUTOSAVE_VERSION),
            ..ConfigFile::default()
        };
        std::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();

        let store = ProfileStore::load(Some(config_path), mem_secrets());
        assert!(!store.needs_seed_from_live());
        let auto_profile = AutoProfileManager::new(Arc::new(NoopForegroundWatcher));
        let apply_depth = AtomicUsize::new(0);

        // 3. Start runtime with 0 devices present at startup (simulating delayed USB enumeration).
        let hid_devices = Arc::new(Mutex::new(Vec::new()));
        let applied = Arc::new(Mutex::new(Vec::new()));
        let rt = Runtime::start_with(
            RuntimeConfig {
                plugin_dirs: vec![],
                state_path,
                enable_hidapi: false,
                enable_usb: false,
                enable_gpu_i2c: false,
                enable_smbus_ram: false,
                enable_serial: false,
                enable_virtual_demo: false,
                ..Default::default()
            },
            vec![Arc::new(DynamicHidBackend {
                devices: Arc::clone(&hid_devices),
            })],
            vec![],
            vec![Arc::new(FakeAuraFactory {
                applied: Arc::clone(&applied),
            })],
            vec![],
        )
        .unwrap();
        let mut rx = rt.subscribe();

        // Confirm 0 devices initially.
        let Response::Devices(initial_devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        assert_eq!(initial_devs.len(), 0);

        // 4. Device arrives after startup.
        hid_devices.lock().unwrap().push(aura_hid_descriptor());
        rt.execute(Command::Rescan, Origin::Ui).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_added = false;
        while Instant::now() < deadline {
            match rx.try_recv() {
                Ok(ev) => {
                    let is_added = matches!(ev, zerorgb_api::Event::DeviceAdded(_));
                    let (_outcome, emit_dev) = handle_runtime_event(
                        &rt,
                        &store,
                        &auto_profile,
                        &apply_depth,
                        &canvases_dir,
                        &ev,
                    );
                    if is_added {
                        assert_eq!(emit_dev, Some(DeviceId(AURA_ID.into())));
                        saw_added = true;
                        break;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(saw_added, "DeviceAdded was not received after rescan");

        // Drain any StateChanged events emitted by apply_device: they must NOT overwrite "test"
        // with the pre-apply #0080ff live state.
        std::thread::sleep(Duration::from_millis(50));
        while let Ok(ev) = rx.try_recv() {
            let _ =
                handle_runtime_event(&rt, &store, &auto_profile, &apply_depth, &canvases_dir, &ev);
        }

        // Verify runtime and profile both have #ff0040 (not pre-apply #0080ff).
        let Response::Devices(devs) = rt.query(Query::Devices).unwrap() else {
            panic!("expected devices");
        };
        let aura = devs.iter().find(|d| d.info.id.as_str() == AURA_ID).unwrap();
        assert_eq!(aura.lighting.get("argb0").unwrap().mode, profile_color);
        assert_eq!(
            store
                .get("p_test")
                .unwrap()
                .devices
                .iter()
                .find(|d| d.device.as_str() == AURA_ID)
                .unwrap()
                .lighting
                .get("argb0"),
            Some(&profile_color)
        );

        // 5. Subsequent user edit DOES auto-save into "test".
        let user_edit = LightingMode::Static {
            color: Rgb::new(0x00, 0xFF, 0x80),
        };
        rt.execute(
            Command::SetLighting {
                target: Target::Zone {
                    device: DeviceId(AURA_ID.into()),
                    zone: "argb0".into(),
                },
                mode: user_edit.clone(),
                ttl_secs: None,
            },
            Origin::Ui,
        )
        .unwrap();
        let mut saved = false;
        let deadline2 = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline2 {
            if let Ok(ev) = rx.try_recv() {
                if let (
                    EventSyncOutcome::ProfilesChanged {
                        schedule_autosave: true,
                    },
                    _,
                ) = handle_runtime_event(
                    &rt,
                    &store,
                    &auto_profile,
                    &apply_depth,
                    &canvases_dir,
                    &ev,
                ) {
                    saved = true;
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(saved, "user edit after DeviceAdded should auto-save");
        store.flush().unwrap();
        assert_eq!(
            store
                .get("p_test")
                .unwrap()
                .devices
                .iter()
                .find(|d| d.device.as_str() == AURA_ID)
                .unwrap()
                .lighting
                .get("argb0"),
            Some(&user_edit)
        );

        rt.shutdown();
    }
}
