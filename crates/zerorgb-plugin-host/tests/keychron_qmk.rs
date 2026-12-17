//! End-to-end tests for `plugins/keychron-qmk` against simulated Keychron QMK/ZMK keyboards
//! speaking the VIA + Keychron RGB (`0xA8`) Raw HID protocol over `VirtualBackend` (using the
//! real K3 Pro `3434:0230` probe replies as the reference capture alongside multi-model checks).

use std::path::{Path, PathBuf};
use zerorgb_core::lighting::{EffectParams, LightingMode};
use zerorgb_core::transport::{HidBackend, HidDeviceInfo, TransportHandle, TransportInfo};
use zerorgb_core::{
    DeviceDriver, DriverFactory, Error, LightingFrame, OpenedEndpoint, Rgb, ZoneKind,
};
use zerorgb_plugin_host::PluginFactory;
use zerorgb_transport::{VirtualBackend, VirtualHandle};

fn plugin_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/keychron-qmk")
}

fn pad32(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 32];
    let n = bytes.len().min(32);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

fn keychron_hid_info(
    pid: u16,
    usage_page: u16,
    usage: u16,
    interface_number: i32,
    product: Option<&str>,
) -> HidDeviceInfo {
    HidDeviceInfo {
        path: format!("virtual:kc-{pid:04x}-if{interface_number}-up{usage_page:04x}-u{usage:02x}"),
        vendor_id: 0x3434,
        product_id: pid,
        usage_page,
        usage,
        interface_number,
        serial_number: None,
        manufacturer: Some("Keychron".into()),
        product: product.map(str::to_owned),
    }
}

struct Rig {
    backend: VirtualBackend,
    handle: VirtualHandle,
}

fn rig_device(
    info: HidDeviceInfo,
    feature_reply: &[u8],
    rgb_ver: u16,
    led_count: u16,
    initial_effect: u8,
) -> Rig {
    let backend = VirtualBackend::new();
    let handle = backend.add_device_info(info);
    handle.respond_to_write(&[0x00, 0x01], pad32(&[0x01, 0x00, 0x0C]));
    handle.respond_to_write(&[0x00, 0xA0], pad32(&[0xA0, 0x02, 0x00, 0x02]));
    let mut fw = vec![0xA1];
    fw.extend_from_slice(b"v1.1.0 2025-10-15-17:52:06");
    handle.respond_to_write(&[0x00, 0xA1], pad32(&fw));
    handle.respond_to_write(&[0x00, 0xA2], pad32(feature_reply));
    handle.respond_to_write(
        &[0x00, 0xA8, 0x01],
        pad32(&[
            0xA8,
            0x01,
            0x00,
            (rgb_ver & 0xFF) as u8,
            (rgb_ver >> 8) as u8,
        ]),
    );
    handle.respond_to_write(
        &[0x00, 0xA8, 0x05],
        pad32(&[
            0xA8,
            0x05,
            0x00,
            (led_count & 0xFF) as u8,
            (led_count >> 8) as u8,
        ]),
    );
    handle.respond_to_write(&[0x00, 0x08, 0x03, 0x01], pad32(&[0x08, 0x03, 0x01, 0xFF]));
    handle.respond_to_write(
        &[0x00, 0x08, 0x03, 0x02],
        pad32(&[0x08, 0x03, 0x02, initial_effect]),
    );
    handle.respond_to_write(&[0x00, 0x08, 0x03, 0x03], pad32(&[0x08, 0x03, 0x03, 0x7F]));
    handle.respond_to_write(
        &[0x00, 0x08, 0x03, 0x04],
        pad32(&[0x08, 0x03, 0x04, 0x00, 0xFF]),
    );
    handle.respond_to_write(&[0x00, 0x07, 0x03], pad32(&[0x07, 0x03, 0x00]));
    handle.respond_to_write(&[0x00, 0xA8, 0x08], pad32(&[0xA8, 0x08, 0x00]));
    handle.respond_to_write(&[0x00, 0xA8, 0x0A], pad32(&[0xA8, 0x0A, 0x00]));
    Rig { backend, handle }
}

fn rig_with(pid: u16, features: u16, rgb_ver: u16, led_count: u16, initial_effect: u8) -> Rig {
    rig_device(
        keychron_hid_info(pid, 0xFF60, 0x61, 1, Some("Keychron K3 Pro")),
        &[0xA2, 0x00, (features & 0xFF) as u8, (features >> 8) as u8],
        rgb_ver,
        led_count,
        initial_effect,
    )
}

fn rig_reference() -> Rig {
    rig_with(0x0230, 0x00E3, 1, 84, 24)
}

fn create(rig: &Rig) -> zerorgb_core::Result<Box<dyn DeviceDriver>> {
    let factory = PluginFactory::from_dir(&plugin_dir()).expect("plugin loads");
    let all: Vec<TransportInfo> = rig
        .backend
        .enumerate()
        .unwrap()
        .into_iter()
        .map(TransportInfo::Hid)
        .collect();
    let primary = all
        .iter()
        .find(|i| factory.matches(i))
        .expect("endpoint matches");
    let plan = factory.plan(primary, &all).expect("plan");
    let opened = plan
        .endpoints
        .iter()
        .map(|p| {
            let TransportInfo::Hid(info) = &p.info else {
                panic!("hid only");
            };
            OpenedEndpoint {
                role: p.role.clone(),
                info: p.info.clone(),
                handle: TransportHandle::Hid(rig.backend.open(info).unwrap()),
            }
        })
        .collect();
    factory.create(opened, &Default::default())
}

fn assert_no_eeprom_save(writes: &[Vec<u8>]) {
    for w in writes {
        assert_eq!(w.len(), 33, "all HID reports must be 33 bytes: {w:?}");
        assert_eq!(w[0], 0x00, "report id must be 0x00");
        assert_ne!(w[1], 0x09, "must never send VIA CUSTOM_SAVE (0x09)");
        assert!(
            !(w[1] == 0xA8 && w[2] == 0x02),
            "must never send KEYCHRON_RGB_SAVE (0xA8 0x02)"
        );
    }
}

fn assert_read_only_probe(writes: &[Vec<u8>]) {
    assert_no_eeprom_save(writes);
    for w in writes {
        let is_read = matches!(w[1], 0x01 | 0x08 | 0xA0 | 0xA1 | 0xA2)
            || (w[1] == 0xA8 && matches!(w[2], 0x01 | 0x05));
        assert!(is_read, "unexpected mutating write during probe: {w:02x?}");
    }
}

#[test]
fn manifest_matches_any_keychron_raw_hid_interface() {
    let factory = PluginFactory::from_dir(&plugin_dir()).unwrap();

    // Matches any Keychron QMK/ZMK keyboard or dongle PID exposing 0xFF60:0x61 regardless of interface.
    assert!(factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0x0230,
        0xFF60,
        0x61,
        1,
        Some("Keychron K3 Pro")
    ))));
    assert!(factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0x0610,
        0xFF60,
        0x61,
        1,
        Some("Keychron Q1 Pro")
    ))));
    assert!(factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0x0A30,
        0xFF60,
        0x61,
        2,
        Some("Keychron K3 Max Link")
    ))));

    // Wrong usage page or wrong usage on a Keychron keyboard/peripheral must not match.
    assert!(!factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0x0230, 0x0001, 0x06, 0, None
    ))));
    assert!(!factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0x0230, 0xFF60, 0x62, 1, None
    ))));
    assert!(!factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0x0230, 0xFF00, 0x61, 1, None
    ))));
    assert!(!factory.matches(&TransportInfo::Hid(keychron_hid_info(
        0xD060,
        0xFF0B,
        0x01,
        1,
        Some("Keychron M6")
    ))));

    // Non-Keychron vendor with VIA Raw HID must not match.
    let mut non_kc = keychron_hid_info(0x0230, 0xFF60, 0x61, 1, None);
    non_kc.vendor_id = 0x1234;
    assert!(!factory.matches(&TransportInfo::Hid(non_kc)));
}

#[test]
fn probe_reads_led_count_and_effects_without_mutating_writes() {
    let r = rig_reference();
    let drv = create(&r).expect("probe succeeds");
    let info = drv.info();
    assert_eq!(info.name, "Keychron K3 Pro");
    assert_eq!(info.vendor, "Keychron");
    // OpenRGB mapping detects DEVICE_TYPE_KEYBOARD via "keyboard" in name/plugin_id.
    assert!(info.plugin_id.contains("keyboard"));
    assert_eq!(info.max_fps, 20);
    assert_eq!(info.zones.len(), 1);
    let z = &info.zones[0];
    assert_eq!(z.id, "keyboard");
    assert_eq!(z.led_count, 84);
    assert_eq!(z.kind, ZoneKind::Linear);
    assert_eq!(z.hardware_effects.len(), 21);
    assert!(z.hardware_effects.iter().any(|e| e.id == "hw:breathing"));
    assert!(z
        .hardware_effects
        .iter()
        .any(|e| e.id == "hw:cycle_left_right"));
    assert!(z.hardware_effects.iter().any(|e| e.id == "hw:solid_splash"));

    assert_read_only_probe(&r.handle.writes());
}

#[test]
fn probe_supports_other_models_and_zmk_feature_layout() {
    // Q1 Pro PID (0x0610), interface 2, 82 LEDs, ZMK-style 0xA2 layout (b0 != 0 -> 0x0083) with
    // rgb_ver = 0 so KC_FEATURE_KEYCHRON_RGB (0x0080) from the ZMK byte offset decides support.
    let r = rig_device(
        keychron_hid_info(0x0610, 0xFF60, 0x61, 2, Some("Keychron Q1 Pro")),
        &[0xA2, 0x83, 0x00, 0x00],
        0,
        82,
        5,
    );
    let drv = create(&r).expect("ZMK feature layout probe succeeds");
    assert_eq!(drv.info().name, "Keychron Q1 Pro");
    assert_eq!(drv.info().zones[0].led_count, 82);
    assert_read_only_probe(&r.handle.writes());

    // Empty product string falls back to the generic Keychron name.
    let r = rig_device(
        keychron_hid_info(0x0A30, 0xFF60, 0x61, 2, Some("")),
        &[0xA2, 0x00, 0x80, 0x00],
        1,
        104,
        5,
    );
    let drv = create(&r).expect("probe with empty product name succeeds");
    assert_eq!(drv.info().name, "Keychron QMK/ZMK Keyboard");
    assert_eq!(drv.info().zones[0].led_count, 104);
    assert_read_only_probe(&r.handle.writes());
}

#[test]
fn probe_declines_unsupported_or_invalid_devices_without_writes() {
    // Neither KC_FEATURE_KEYCHRON_RGB bit nor non-zero Keychron RGB protocol version.
    let r = rig_with(0x0230, 0x0063, 0, 84, 5);
    assert!(matches!(create(&r), Err(Error::Unsupported(_))));
    assert_read_only_probe(&r.handle.writes());

    // Feature bit absent, but Keychron RGB protocol responds with version >= 1 -> accepted.
    let r = rig_with(0x0230, 0x0000, 1, 84, 5);
    assert!(create(&r).is_ok());

    // Zero LED count -> declined.
    let r = rig_with(0x0230, 0x00E3, 1, 0, 5);
    assert!(matches!(create(&r), Err(Error::Unsupported(_))));
    assert_read_only_probe(&r.handle.writes());

    // 16-bit LED count > MAX_LEDS (256) -> declined without mutating writes.
    let r = rig_with(0x0230, 0x00E3, 1, 256, 5);
    assert!(matches!(create(&r), Err(Error::Unsupported(_))));
    assert_read_only_probe(&r.handle.writes());

    // Silent HID endpoint (timeout on VIA protocol query) -> declined.
    let backend = VirtualBackend::new();
    backend.add_device_info(keychron_hid_info(
        0x0230,
        0xFF60,
        0x61,
        1,
        Some("Keychron K3 Pro"),
    ));
    let factory = PluginFactory::from_dir(&plugin_dir()).unwrap();
    let info = backend.enumerate().unwrap().remove(0);
    let res = factory.create(
        vec![OpenedEndpoint {
            role: "main".into(),
            info: TransportInfo::Hid(info.clone()),
            handle: TransportHandle::Hid(backend.open(&info).unwrap()),
        }],
        &Default::default(),
    );
    assert!(matches!(res, Err(Error::Unsupported(_))));
}

#[test]
fn apply_mode_handles_off_static_hw_effects_and_declines_software() {
    let r = rig_reference();
    let mut drv = create(&r).unwrap();
    let baseline = r.handle.writes().len();

    // Off -> effect 0
    assert!(drv
        .apply_hardware_mode("keyboard", &LightingMode::Off)
        .unwrap());
    let w = &r.handle.writes()[baseline..];
    assert_eq!(w.len(), 1);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 0x00]);

    // Static yellow (#FFFF00 -> H=43, S=255, V=255)
    let before = r.handle.writes().len();
    assert!(drv
        .apply_hardware_mode(
            "keyboard",
            &LightingMode::Static {
                color: Rgb::new(255, 255, 0),
            },
        )
        .unwrap());
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 3);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 0x01]);
    assert_eq!(&w[1][..6], &[0x00, 0x07, 0x03, 0x04, 43, 255]);
    assert_eq!(&w[2][..5], &[0x00, 0x07, 0x03, 0x01, 255]);

    // Static white (#FFFFFF -> H=0, S=0, V=255)
    let before = r.handle.writes().len();
    assert!(drv
        .apply_hardware_mode("keyboard", &LightingMode::Static { color: Rgb::WHITE },)
        .unwrap());
    let w = &r.handle.writes()[before..];
    assert_eq!(&w[1][..6], &[0x00, 0x07, 0x03, 0x04, 0, 0]);
    assert_eq!(&w[2][..5], &[0x00, 0x07, 0x03, 0x01, 255]);

    // Static black -> effect 0
    let before = r.handle.writes().len();
    assert!(drv
        .apply_hardware_mode("keyboard", &LightingMode::Static { color: Rgb::BLACK },)
        .unwrap());
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 1);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 0x00]);

    // hw:breathing (colors=1, speed=true) with Blue, speed=40, brightness=50
    let before = r.handle.writes().len();
    assert!(drv
        .apply_hardware_mode(
            "keyboard",
            &LightingMode::Effect {
                effect: "hw:breathing".into(),
                params: EffectParams {
                    values: Default::default(),
                    smoothness: 8,
                    speed: 40,
                    brightness: 50,
                    colors: vec![Rgb::new(0, 0, 255)],
                    reverse: false,
                },
            },
        )
        .unwrap());
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 4);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 2]);
    assert_eq!(&w[1][..6], &[0x00, 0x07, 0x03, 0x04, 171, 255]);
    assert_eq!(&w[2][..5], &[0x00, 0x07, 0x03, 0x01, 128]);
    assert_eq!(&w[3][..5], &[0x00, 0x07, 0x03, 0x03, 102]);

    // hw:typing_heatmap (colors=0, speed=false)
    let before = r.handle.writes().len();
    assert!(drv
        .apply_hardware_mode(
            "keyboard",
            &LightingMode::Effect {
                effect: "hw:typing_heatmap".into(),
                params: EffectParams {
                    values: Default::default(),
                    smoothness: 8,
                    speed: 90,
                    brightness: 60,
                    colors: vec![],
                    reverse: false,
                },
            },
        )
        .unwrap());
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 2);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 16]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 153]);

    // Every advertised hardware effect succeeds.
    let effects = drv.info().zones[0].hardware_effects.clone();
    for fx in effects {
        assert!(
            drv.apply_hardware_mode(
                "keyboard",
                &LightingMode::Effect {
                    effect: fx.id.clone(),
                    params: Default::default(),
                },
            )
            .unwrap(),
            "{}",
            fx.id
        );
    }

    // Software effect is declined without bus IO.
    let before = r.handle.writes().len();
    assert!(!drv
        .apply_hardware_mode(
            "keyboard",
            &LightingMode::Effect {
                effect: "rainbow_wave".into(),
                params: Default::default(),
            },
        )
        .unwrap());
    assert_eq!(r.handle.writes().len(), before);
    assert_no_eeprom_save(&r.handle.writes());
}

#[test]
fn render_enters_direct_once_chunks_hsv_and_skips_unchanged() {
    let r = rig_reference();
    let mut drv = create(&r).unwrap();
    let before = r.handle.writes().len();

    let mut colors = vec![Rgb::new(255, 0, 0); 84];
    colors[0] = Rgb::new(255, 0, 0); // Red     -> (0, 255, 255)
    colors[1] = Rgb::new(0, 255, 0); // Green   -> (85, 255, 255)
    colors[2] = Rgb::new(0, 0, 255); // Blue    -> (171, 255, 255)
    colors[3] = Rgb::new(0, 255, 255); // Cyan  -> (128, 255, 255)
    colors[4] = Rgb::new(255, 255, 0); // Yellow-> (43, 255, 255)
    colors[5] = Rgb::WHITE; // White           -> (0, 0, 255)
    colors[6] = Rgb::BLACK; // Black           -> (0, 0, 0)

    let mut frame = LightingFrame::default();
    frame.zones.insert("keyboard".into(), colors.clone());
    drv.render(&frame).unwrap();

    let w = &r.handle.writes()[before..];
    // 3 setup commands (effect=23 first, then brightness=255, per_key_type=0) + 10 chunks = 13 packets.
    assert_eq!(w.len(), 13);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 23]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 255]);
    assert_eq!(&w[2][..4], &[0x00, 0xA8, 0x08, 0x00]);

    // Chunk 0: LEDs 0..9
    assert_eq!(&w[3][..5], &[0x00, 0xA8, 0x0A, 0, 9]);
    assert_eq!(
        &w[3][5..26],
        &[
            0, 255, 255, // Red
            85, 255, 255, // Green
            171, 255, 255, // Blue
            128, 255, 255, // Cyan
            43, 255, 255, // Yellow
            0, 0, 255, // White
            0, 0, 0, // Black
        ]
    );
    // Final chunk 9: LEDs 81..84 (3 LEDs)
    assert_eq!(&w[12][..5], &[0x00, 0xA8, 0x0A, 81, 3]);

    // Duplicate frame produces zero bus traffic.
    let before_dup = r.handle.writes().len();
    drv.render(&frame).unwrap();
    assert_eq!(r.handle.writes().len(), before_dup);

    // Changing only LED 83 sends only the last chunk (no mode-switch repeat).
    colors[83] = Rgb::new(0, 0, 255);
    frame.zones.insert("keyboard".into(), colors);
    drv.render(&frame).unwrap();
    let w = &r.handle.writes()[before_dup..];
    assert_eq!(w.len(), 1);
    assert_eq!(
        &w[0][..14],
        &[
            0x00, 0xA8, 0x0A, 81, 3, // header
            0, 255, 255, // LED 81 (Red)
            0, 255, 255, // LED 82 (Red)
            171, 255, 255, // LED 83 (Blue)
        ]
    );

    // Non-uniform frame at ~50% peak brightness (max_v = 128) updates global brightness to 128
    // and normalizes peak LED wire V to 255; scaling proportionally to max_v = 64 sends only
    // 1 global brightness packet without re-entering Direct or resending unchanged LED chunks.
    let r2 = rig_reference();
    let mut drv2 = create(&r2).unwrap();
    let mut dim_colors = vec![Rgb::BLACK; 84];
    dim_colors[0] = Rgb::new(128, 0, 0);
    dim_colors[1] = Rgb::new(0, 64, 0);
    let mut dim_frame = LightingFrame::default();
    dim_frame.zones.insert("keyboard".into(), dim_colors);
    let before_dim = r2.handle.writes().len();
    drv2.render(&dim_frame).unwrap();
    let w = &r2.handle.writes()[before_dim..];
    assert_eq!(w.len(), 13);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 23]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 128]);
    assert_eq!(&w[2][..4], &[0x00, 0xA8, 0x08, 0x00]);
    assert_eq!(&w[3][5..11], &[0, 255, 255, 85, 255, 128]);

    let before_scale = r2.handle.writes().len();
    let mut dimmer_colors = vec![Rgb::BLACK; 84];
    dimmer_colors[0] = Rgb::new(64, 0, 0);
    dimmer_colors[1] = Rgb::new(0, 32, 0);
    dim_frame.zones.insert("keyboard".into(), dimmer_colors);
    drv2.render(&dim_frame).unwrap();
    let w = &r2.handle.writes()[before_scale..];
    assert_eq!(w.len(), 1);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x01, 64]);

    assert_no_eeprom_save(&r.handle.writes());
    assert_no_eeprom_save(&r2.handle.writes());
}

#[test]
fn render_non_uniform_frame_with_black_keys() {
    let r = rig_reference();
    let mut drv = create(&r).unwrap();
    let before = r.handle.writes().len();

    let mut colors = vec![Rgb::BLACK; 84];
    colors[0] = Rgb::new(255, 0, 0);
    colors[1] = Rgb::BLACK;
    colors[2] = Rgb::new(0, 128, 0);

    let mut frame = LightingFrame::default();
    frame.zones.insert("keyboard".into(), colors);
    drv.render(&frame).unwrap();

    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 13);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 23]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 255]);
    assert_eq!(&w[2][..4], &[0x00, 0xA8, 0x08, 0x00]);
    assert_eq!(&w[3][..5], &[0x00, 0xA8, 0x0A, 0, 9]);
    assert_eq!(
        &w[3][5..23],
        &[
            0, 255, 255, // LED 0: red
            0, 0, 0, // LED 1: black
            85, 255, 128, // LED 2: dim green
            0, 0, 0, // LED 3: black
            0, 0, 0, // LED 4: black
            0, 0, 0, // LED 5: black
        ]
    );
    assert_eq!(
        &w[12][..14],
        &[0x00, 0xA8, 0x0A, 81, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_no_eeprom_save(&r.handle.writes());
}

#[test]
fn uniform_frames_use_solid_fast_path_for_smooth_breathing() {
    let r = rig_reference();
    let mut drv = create(&r).unwrap();

    let send_solid = |drv: &mut Box<dyn DeviceDriver>, c: Rgb| {
        let mut frame = LightingFrame::default();
        frame.zones.insert("keyboard".into(), vec![c; 84]);
        drv.render(&frame).unwrap();
    };

    // Frame 0: black trough (0,0,0) -> enters Solid (effect=1), brightness=0, NO color(0,0).
    let b0 = r.handle.writes().len();
    send_solid(&mut drv, Rgb::BLACK);
    let w = &r.handle.writes()[b0..];
    assert_eq!(w.len(), 2);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 1]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 0]);

    // Frame 1: dim red (10,0,0) -> sets color (0, 255), then brightness 10.
    let b1 = r.handle.writes().len();
    send_solid(&mut drv, Rgb::new(10, 0, 0));
    let w = &r.handle.writes()[b1..];
    assert_eq!(w.len(), 2);
    assert_eq!(&w[0][..6], &[0x00, 0x07, 0x03, 0x04, 0, 255]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 10]);

    // Frame 2: peak red (255,0,0) -> 1 packet: brightness 255.
    let b2 = r.handle.writes().len();
    send_solid(&mut drv, Rgb::new(255, 0, 0));
    let w = &r.handle.writes()[b2..];
    assert_eq!(w.len(), 1);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x01, 255]);

    // Frame 3: mid red (128,0,0) -> 1 packet: brightness 128.
    let b3 = r.handle.writes().len();
    send_solid(&mut drv, Rgb::new(128, 0, 0));
    let w = &r.handle.writes()[b3..];
    assert_eq!(w.len(), 1);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x01, 128]);

    // Frame 4: trough (0,0,0) -> 1 packet: brightness 0 (never resets color to white!).
    let b4 = r.handle.writes().len();
    send_solid(&mut drv, Rgb::BLACK);
    let w = &r.handle.writes()[b4..];
    assert_eq!(w.len(), 1);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x01, 0]);

    // Frame 5: rise in blue (0,0,20) -> color (171, 255) BEFORE brightness 20.
    let b5 = r.handle.writes().len();
    send_solid(&mut drv, Rgb::new(0, 0, 20));
    let w = &r.handle.writes()[b5..];
    assert_eq!(w.len(), 2);
    assert_eq!(&w[0][..6], &[0x00, 0x07, 0x03, 0x04, 171, 255]);
    assert_eq!(&w[1][..5], &[0x00, 0x07, 0x03, 0x01, 20]);

    // Duplicate frame produces zero writes.
    let b_dup = r.handle.writes().len();
    send_solid(&mut drv, Rgb::new(0, 0, 20));
    assert_eq!(r.handle.writes().len(), b_dup);

    // Switch solid -> non-uniform direct -> back to solid -> shutdown restores initial_hw.
    let mut mixed = vec![Rgb::new(255, 0, 0); 84];
    mixed[1] = Rgb::new(0, 255, 0);
    let mut mixed_frame = LightingFrame::default();
    mixed_frame.zones.insert("keyboard".into(), mixed);
    let b_dir = r.handle.writes().len();
    drv.render(&mixed_frame).unwrap();
    let w = &r.handle.writes()[b_dir..];
    assert_eq!(w.len(), 13);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 23]);

    let b_back = r.handle.writes().len();
    send_solid(&mut drv, Rgb::new(255, 0, 0));
    let w = &r.handle.writes()[b_back..];
    assert_eq!(w.len(), 3);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 1]);
    assert_eq!(&w[1][..6], &[0x00, 0x07, 0x03, 0x04, 0, 255]);
    assert_eq!(&w[2][..5], &[0x00, 0x07, 0x03, 0x01, 255]);

    let b_shut = r.handle.writes().len();
    drv.shutdown();
    let w = &r.handle.writes()[b_shut..];
    assert_eq!(w.len(), 4);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 24]);

    assert_no_eeprom_save(&r.handle.writes());
}

#[test]
fn shutdown_restores_last_hw_or_initial_or_fallback() {
    let mut uniform_frame = LightingFrame::default();
    uniform_frame
        .zones
        .insert("keyboard".into(), vec![Rgb::new(0, 255, 0); 84]);
    let mut mixed_colors = vec![Rgb::new(0, 255, 0); 84];
    mixed_colors[0] = Rgb::new(255, 0, 0);
    let mut direct_frame = LightingFrame::default();
    direct_frame.zones.insert("keyboard".into(), mixed_colors);

    // Case A1: uniform streaming without prior apply_mode -> restores initial_hw (effect 24).
    let r = rig_with(0x0230, 0x00E3, 1, 84, 24);
    let mut drv = create(&r).unwrap();
    drv.render(&uniform_frame).unwrap();
    let before = r.handle.writes().len();
    drv.shutdown();
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 4);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 24]);
    assert_eq!(&w[1][..6], &[0x00, 0x07, 0x03, 0x04, 0, 255]);
    assert_eq!(&w[2][..5], &[0x00, 0x07, 0x03, 0x01, 255]);
    assert_eq!(&w[3][..5], &[0x00, 0x07, 0x03, 0x03, 127]);

    // Case A2: non-uniform Direct streaming without prior apply_mode -> restores initial_hw (effect 24).
    let r = rig_with(0x0230, 0x00E3, 1, 84, 24);
    let mut drv = create(&r).unwrap();
    drv.render(&direct_frame).unwrap();
    let before = r.handle.writes().len();
    drv.shutdown();
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 4);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 24]);

    // Case B: initial_hw was already PER_KEY_RGB (23) -> falls back to Cycle Left Right (5).
    let r = rig_with(0x0230, 0x00E3, 1, 84, 23);
    let mut drv = create(&r).unwrap();
    drv.render(&direct_frame).unwrap();
    let before = r.handle.writes().len();
    drv.shutdown();
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 4);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 5]);

    // Case C: apply_mode set hw:breathing before streaming -> restores hw:breathing (effect 2).
    let r = rig_reference();
    let mut drv = create(&r).unwrap();
    drv.apply_hardware_mode(
        "keyboard",
        &LightingMode::Effect {
            effect: "hw:breathing".into(),
            params: EffectParams {
                values: Default::default(),
                smoothness: 8,
                speed: 20,
                brightness: 100,
                colors: vec![Rgb::new(255, 0, 0)],
                reverse: false,
            },
        },
    )
    .unwrap();
    drv.render(&uniform_frame).unwrap();
    let before = r.handle.writes().len();
    drv.shutdown();
    let w = &r.handle.writes()[before..];
    assert_eq!(w.len(), 4);
    assert_eq!(&w[0][..5], &[0x00, 0x07, 0x03, 0x02, 2]);
    assert_eq!(&w[1][..6], &[0x00, 0x07, 0x03, 0x04, 0, 255]);
    assert_eq!(&w[2][..5], &[0x00, 0x07, 0x03, 0x01, 255]);
    assert_eq!(&w[3][..5], &[0x00, 0x07, 0x03, 0x03, 51]);

    // Case D: idle shutdown without entering Direct -> zero writes.
    let r = rig_reference();
    let mut drv = create(&r).unwrap();
    let before = r.handle.writes().len();
    drv.shutdown();
    assert_eq!(r.handle.writes().len(), before);
    assert_no_eeprom_save(&r.handle.writes());
}
