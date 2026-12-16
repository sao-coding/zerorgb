//! `plugins/royuan-keyboard` (Royuan "legacy" profile, POJUN / Epomaker TH80 Pro class).
//!
//! The expected byte layouts are written out here independently of the Luau code, from OpenRGB
//! (GPL-2.0-or-later) commit 8e12f5b645977b1445a01595d0fe9942b04d8e0e,
//! `EpomakerController.h` / `RGBController_EpomakerController.cpp` / `RoyuanKeyboardController.cpp`.

use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zerorgb_core::lighting::{EffectParams, LightingMode};
use zerorgb_core::transport::{HidDevice, HidDeviceInfo, TransportHandle, TransportInfo};
use zerorgb_core::{DeviceDriver, DriverFactory, Error, OpenedEndpoint, Rgb, PRIMARY_ROLE};
use zerorgb_plugin_host::PluginFactory;

fn plugin_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/royuan-keyboard")
}

#[derive(Default)]
struct State {
    features: Vec<Vec<u8>>,
    other_io: usize,
    /// GET_LEDPARAM (0x87) requests: the only read the plugin ever sends.
    ident_requests: usize,
    ident_reads: usize,
    /// Reply to the GET_REV read (report id byte first); empty = no data.
    ident_reply: Vec<u8>,
    /// The keyboard's stored picture (384 bytes): written by 0x0C frames and 0x14 keys, read by
    /// 0x8C pages.
    pic: Vec<u8>,
    /// Answer to the next GET_REPORT (set by a 0x8C request).
    reply: Option<Vec<u8>>,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

struct FakeDev {
    info: HidDeviceInfo,
    state: Fake,
}

impl HidDevice for FakeDev {
    fn info(&self) -> &HidDeviceInfo {
        &self.info
    }
    fn write(&mut self, data: &[u8]) -> zerorgb_core::Result<usize> {
        self.state.0.lock().other_io += 1;
        Ok(data.len())
    }
    fn send_feature_report(&mut self, data: &[u8]) -> zerorgb_core::Result<()> {
        let mut s = self.state.0.lock();
        if data.get(1) == Some(&0x87) {
            // GET_LEDPARAM: only answered with the BIT7 ones-complement checksum (verified).
            assert_eq!(data[8], 0x78, "BIT7 checksum of 0x87");
            assert!(data.iter().skip(2).take(6).all(|&b| b == 0));
            s.ident_requests += 1;
        } else {
            s.features.push(data.to_vec());
            if s.pic.is_empty() {
                s.pic = vec![0; 384];
            }
            match data.get(1) {
                Some(0x0C) => {
                    let at = data[5] as usize * 56;
                    for i in 0..56 {
                        if at + i < 384 {
                            s.pic[at + i] = data[9 + i];
                        }
                    }
                }
                Some(0x14) => {
                    let at = data[3] as usize * 3;
                    let rgb = [data[9], data[10], data[11]];
                    s.pic[at..at + 3].copy_from_slice(&rgb);
                }
                Some(0x8C) => {
                    let page = data[3] as usize;
                    let mut r = vec![0u8; 65];
                    r[1..65].copy_from_slice(&s.pic[page * 64..page * 64 + 64]);
                    s.reply = Some(r);
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> zerorgb_core::Result<usize> {
        let mut s = self.state.0.lock();
        s.ident_reads += 1;
        let src = s.reply.take().unwrap_or_else(|| s.ident_reply.clone());
        let n = src.len().min(buf.len());
        buf[..n].copy_from_slice(&src[..n]);
        Ok(n)
    }
    fn read_timeout(&mut self, _buf: &mut [u8], _t: i32) -> zerorgb_core::Result<usize> {
        self.state.0.lock().other_io += 1;
        Ok(0)
    }
}

fn info(pid: u16, interface: i32) -> HidDeviceInfo {
    HidDeviceInfo {
        path: "fake:royuan".into(),
        vendor_id: 0x3151,
        product_id: pid,
        usage_page: 0xFF02,
        usage: 2,
        interface_number: interface,
        serial_number: Some("R1".into()),
        manufacturer: None,
        product: Some("POJUN".into()),
    }
}

fn factory() -> PluginFactory {
    PluginFactory::from_dir(&plugin_dir()).expect("plugin loads")
}

fn driver(random: bool) -> (Box<dyn DeviceDriver>, Fake) {
    let fake = Fake::default();
    let i = info(0x4010, 2);
    let ep = OpenedEndpoint {
        role: PRIMARY_ROLE.into(),
        info: TransportInfo::Hid(i.clone()),
        handle: TransportHandle::Hid(Box::new(FakeDev {
            info: i,
            state: fake.clone(),
        })),
    };
    let mut settings = zerorgb_core::settings::DeviceSettings::new();
    settings.insert(
        "random_colors".into(),
        zerorgb_core::settings::SettingValue::Bool(random),
    );
    let d = factory().create(vec![ep], &settings).expect("driver");
    (d, fake)
}

fn apply(d: &mut Box<dyn DeviceDriver>, mode: LightingMode) -> bool {
    let ok = d.apply_hardware_mode("keyboard", &mode).expect("apply");
    d.flush_lighting().expect("flush");
    ok
}

fn effect(id: &str, speed: u8, brightness: u8, color: Option<Rgb>) -> LightingMode {
    LightingMode::Effect {
        effect: id.into(),
        params: EffectParams {
            values: Default::default(),
            smoothness: 8,
            speed,
            brightness,
            colors: color.into_iter().collect(),
            reverse: false,
        },
    }
}

/// Independent NextPowerOfTwo checksum of OpenRGB's `CalculateChecksum`.
fn checksum(bytes: &[u8]) -> u8 {
    let sum: u32 = bytes.iter().map(|&b| u32::from(b)).sum();
    let mut p = 1u32;
    while p < sum {
        p <<= 1;
    }
    (p.wrapping_sub(sum).wrapping_sub(1) & 0xFF) as u8
}

/// Expected report: report id 0, then bytes 1..=9 of OpenRGB's SendUpdate, rest 0.
fn expected(mode: u8, speed: u8, brightness: u8, option_dazzle: u8, rgb: [u8; 3]) -> Vec<u8> {
    let mut v = vec![0u8; 65];
    v[1] = 0x07;
    v[2] = mode;
    v[3] = speed;
    v[4] = brightness;
    v[5] = option_dazzle;
    v[6..9].copy_from_slice(&rgb);
    v[9] = checksum(&v[1..9]);
    v
}

#[test]
fn checksum_hand_computed_vectors() {
    // Hand computed: sum -> next power of two -> (p - sum - 1) & 0xFF.
    let cases: [(&[u8], u8); 7] = [
        (&[0; 8], 0x00),                       // sum 0   -> p 1    -> 0
        (&[1, 0, 0, 0, 0, 0, 0, 0], 0xFF),     // sum 1   -> p 1    -> -1
        (&[7, 0, 0, 0, 7, 0, 0, 0], 0x01),     // sum 14  -> p 16   -> 1
        (&[7, 1, 0, 4, 7, 255, 128, 0], 0x6D), // sum 402 -> p 512  -> 109
        (&[255, 1, 0, 0, 0, 0, 0, 0], 0xFF),   // sum 256 -> p 256  -> -1
        (&[255, 2, 0, 0, 0, 0, 0, 0], 0xFE),   // sum 257 -> p 512  -> 254
        (&[255; 8], 0x07),                     // sum 2040 -> p 2048 -> 7
    ];
    let f = factory();
    f.with_script_vm("return require(\"royuan\")", |lua, v| {
        let mlua::Value::Table(t) = v else {
            panic!("module table")
        };
        let func: mlua::Function = t.get("checksum")?;
        for (bytes, want) in cases {
            assert_eq!(checksum(bytes), want, "test oracle {bytes:?}");
            let arr = lua.create_sequence_from(bytes.iter().copied())?;
            let got: u8 = func.call((arr, 1, 8))?;
            assert_eq!(got, want, "luau checksum of {bytes:?}");
        }
        Ok(())
    })
    .unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn matches_only_interface_2_of_the_two_pids() {
    let f = factory();
    let m = |pid, iface| f.matches(&TransportInfo::Hid(info(pid, iface)));
    assert!(m(0x4010, 2));
    assert!(m(0x4011, 2));
    for iface in [0, 1, 3] {
        assert!(!m(0x4010, iface), "interface {iface}");
        assert!(!m(0x4011, iface), "interface {iface}");
    }
    // Other Royuan profiles (Akko 0x4003, 0x4015, 0x5029) must not be claimed.
    for pid in [0x4003, 0x4015, 0x5029] {
        assert!(!m(pid, 2));
    }
}

#[test]
fn static_off_and_every_mode_layout() {
    let c = Rgb {
        r: 0x12,
        g: 0xAB,
        b: 0xFE,
    };

    // Off / static.
    let (mut d, fake) = driver(false);
    assert!(apply(&mut d, LightingMode::Static { color: c }));
    assert_eq!(
        fake.0.lock().features[0],
        expected(0x01, 0, 4, 0x07, [0x12, 0xAB, 0xFE])
    );
    let (mut d, fake) = driver(false);
    assert!(apply(&mut d, LightingMode::Off));
    assert_eq!(
        fake.0.lock().features[0],
        expected(0x00, 0, 0, 0x07, [0, 0, 0])
    );

    // (effect id, mode, speed max (None = no speed), supports random, option byte)
    #[rustfmt::skip]
    let table: &[(&str, u8, Option<u8>, bool, u8)] = &[
        ("breathing", 0x02, Some(5), false, 0x00),
        ("spectrum_cycle", 0x03, Some(4), false, 0x00),
        ("drift", 0x04, Some(5), true, 0x00),
        ("drift_left", 0x04, Some(5), true, 0x10),
        ("drift_down", 0x04, Some(5), true, 0x20),
        ("drift_up", 0x04, Some(5), true, 0x30),
        ("waves_ripple", 0x05, None, true, 0x00),
        ("stars_twinkle", 0x06, Some(5), true, 0x00),
        ("steady_stream", 0x07, Some(5), true, 0x00),
        ("steady_stream_return", 0x07, Some(5), true, 0x10),
        ("reactive", 0x08, Some(5), true, 0x00),
        ("peaks_rising", 0x09, Some(5), true, 0x00),
        ("sine_wave", 0x0A, Some(5), true, 0x00),
        ("caispring_surging", 0x0B, Some(5), true, 0x00),
        ("caispring_surging_in", 0x0B, Some(5), true, 0x10),
        ("flowers_blooming", 0x0C, Some(5), true, 0x00),
        ("flowers_blooming_left", 0x0C, Some(5), true, 0x10),
        ("laser", 0x0E, Some(5), true, 0x00),
        ("peak_turn", 0x0F, Some(4), true, 0x00),
        ("peak_turn_clockwise", 0x0F, Some(4), true, 0x10),
        ("inclined_rain", 0x10, Some(5), true, 0x00),
        ("snow", 0x11, Some(4), true, 0x00),
        ("meteor", 0x12, Some(4), true, 0x00),
        ("through_the_snow", 0x13, Some(4), true, 0x00),
    ];
    for &(id, mode, speed_max, random, option) in table {
        for random_on in [false, true] {
            let (mut d, fake) = driver(random_on);
            let hw = format!("hw:{id}");
            assert!(apply(&mut d, effect(&hw, 100, 100, Some(c))), "{hw}");
            let dazzle = if random && random_on { 0x08 } else { 0x07 };
            let colour = if id == "spectrum_cycle" {
                [0; 3]
            } else {
                [c.r, c.g, c.b]
            };
            let want = expected(mode, speed_max.unwrap_or(0), 4, option | dazzle, colour);
            let got = fake.0.lock().features.clone();
            assert_eq!(got, vec![want], "{hw} random={random_on}");
        }
        // Mid-range speed / brightness scale linearly and are rounded.
        let (mut d, fake) = driver(false);
        apply(&mut d, effect(&format!("hw:{id}"), 50, 50, Some(c)));
        let want_speed = speed_max.map_or(0, |m| (f64::from(m) / 2.0).round() as u8);
        assert_eq!(fake.0.lock().features[0][3], want_speed, "{id} speed");
        assert_eq!(fake.0.lock().features[0][4], 2, "{id} brightness");
    }
}

#[test]
fn safety_rules_no_streaming_no_other_commands() {
    let (mut d, fake) = driver(false);
    let red = Rgb { r: 255, g: 0, b: 0 };
    let st = || LightingMode::Static { color: red };

    // First write goes out; the identical state is never written again.
    assert!(apply(&mut d, st()));
    assert!(apply(&mut d, st()));
    assert!(apply(&mut d, st()));
    assert_eq!(
        fake.0.lock().features.len(),
        1,
        "unchanged state must not be re-sent"
    );

    // A changed state is sent, but not faster than once per 500 ms.
    let t = std::time::Instant::now();
    assert!(apply(&mut d, effect("hw:breathing", 50, 100, Some(red))));
    assert!(
        t.elapsed() >= std::time::Duration::from_millis(450),
        "writes must be paced"
    );
    assert_eq!(fake.0.lock().features.len(), 2);

    // Software effects / frames never become writes.
    assert!(!apply(&mut d, effect("rainbow_wave", 50, 100, None)));
    let frame = zerorgb_core::LightingFrame::default();
    let _ = d.render(&frame);
    d.shutdown();
    let s = fake.0.lock();
    assert_eq!(
        s.features.len(),
        2,
        "no write for software effects, render or shutdown"
    );
    assert_eq!(s.other_io, 0, "no output report or input read");
    assert_eq!(
        (s.ident_requests, s.ident_reads),
        (0, 0),
        "the plugin never reads from the keyboard"
    );
    for f in &s.features {
        assert_eq!(f.len(), 65);
        assert_eq!(f[0], 0x00, "report id");
        assert_eq!(f[1], 0x07, "only SET_LED_PARAMS");
        assert!(f[10..].iter().all(|&b| b == 0));
    }
}

#[test]
fn unknown_effect_is_rejected() {
    let (mut d, fake) = driver(false);
    let r = d.apply_hardware_mode("keyboard", &effect("hw:nope", 50, 50, None));
    assert!(matches!(r, Err(Error::InvalidArgument(_))));
    assert_eq!(fake.0.lock().features, [] as [std::vec::Vec<u8>; 0]);
}

// ---------------------------------------------------------------------------------------------
// PK02 per-key profile. Byte layouts below are written from the vendor protocol notes in
// docs/hardware/royuan-keyboard.md, independently of the Luau code. Unverified on hardware.
// ---------------------------------------------------------------------------------------------

use zerorgb_core::settings::SettingValue;
use zerorgb_core::LightingFrame;

fn pk02_driver(
    settings: &[(&str, SettingValue)],
    ident_reply: Vec<u8>,
) -> (Box<dyn DeviceDriver>, Fake) {
    let fake = Fake::default();
    fake.0.lock().ident_reply = ident_reply;
    let i = info(0x4010, 2);
    let ep = OpenedEndpoint {
        role: PRIMARY_ROLE.into(),
        info: TransportInfo::Hid(i.clone()),
        handle: TransportHandle::Hid(Box::new(FakeDev {
            info: i,
            state: fake.clone(),
        })),
    };
    let mut s = zerorgb_core::settings::DeviceSettings::new();
    for (k, v) in settings {
        s.insert((*k).into(), v.clone());
    }
    (factory().create(vec![ep], &s).expect("driver"), fake)
}

fn forced() -> Vec<(&'static str, SettingValue)> {
    vec![("model", SettingValue::Text("pk02".into()))]
}

const PK02_LEDS: usize = 100; // 102 CSV rows, two (ISO \ and ISO #) without a drawn key

fn led_count(d: &dyn DeviceDriver) -> u32 {
    d.info().zones[0].led_count
}

fn frame_of(colors: Vec<Rgb>) -> LightingFrame {
    let mut f = LightingFrame::default();
    f.zones.insert("keyboard".into(), colors);
    f
}

fn ones(bytes: &[u8]) -> u8 {
    0xFF - (bytes.iter().map(|&b| u32::from(b)).sum::<u32>() & 0xFF) as u8
}

#[test]
fn pk02_layout_is_manual_and_sends_no_get_rev() {
    // Default: the legacy single-colour zone, no reads at all (no known model id to detect).
    let (d, fake) = pk02_driver(&[], vec![]);
    assert_eq!(led_count(d.as_ref()), 1);
    assert_eq!(fake.0.lock().ident_requests, 0);
    // Forced by the setting.
    let (d, fake) = pk02_driver(&forced(), vec![]);
    assert_eq!(led_count(d.as_ref()), PK02_LEDS as u32);
    assert_eq!(fake.0.lock().ident_requests, 0);
    // The deprecated `layout` key still selects the model.
    let (d, _) = pk02_driver(&[("layout", SettingValue::Text("pk02".into()))], vec![]);
    assert_eq!(led_count(d.as_ref()), PK02_LEDS as u32);
    // A reply that happens to contain 0x040A changes nothing.
    let mut reply = vec![0u8; 65];
    reply[8] = 0x0A;
    reply[9] = 0x04;
    let (d, _) = pk02_driver(&[], reply);
    assert_eq!(led_count(d.as_ref()), 1);
}

#[test]
fn pk02_profile_uses_ones_complement_for_hardware_modes() {
    let (mut d, fake) = pk02_driver(&forced(), vec![]);
    assert!(apply(
        &mut d,
        LightingMode::Static {
            color: Rgb { r: 10, g: 5, b: 0 }
        }
    ));
    let p = fake.0.lock().features[0].clone();
    assert_eq!(&p[1..9], &[0x07, 0x01, 0, 4, 0x07, 10, 5, 0]);
    assert_eq!(p[9], ones(&p[1..9]));
    assert_ne!(
        p[9],
        checksum(&p[1..9]),
        "npot would differ for this small sum"
    );
}

#[test]
fn pk02_direct_picture_layout_and_write_policy() {
    let (mut d, fake) = pk02_driver(&forced(), vec![]);
    // Writes only: the plugin first reads the stored picture (0x8C) to compare it (the fake keyboard
    // answers with zeros, so the picture differs and is written).
    let writes = |fake: &Fake| -> Vec<Vec<u8>> {
        fake.0
            .lock()
            .features
            .iter()
            .filter(|p| p[1] != 0x8C && p[1] != 0x87)
            .cloned()
            .collect()
    };
    // Direct is never offered to apply_mode: the pass only calls flush.
    d.flush_lighting().unwrap();
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; PK02_LEDS];
    colors[0] = Rgb { r: 1, g: 2, b: 3 }; // Esc, slot 0
    colors[1] = Rgb { r: 4, g: 5, b: 6 }; // `, slot 1
                                          // More than 12 keys differ from the (empty) keyboard picture: the full upload, not per key.
    for c in colors.iter_mut().skip(PK02_LEDS - 14) {
        *c = Rgb { r: 1, g: 1, b: 1 };
    }
    d.render(&frame_of(colors.clone())).unwrap();
    {
        let f = writes(&fake);
        assert_eq!(f.len(), 8, "7 SET_USERPIC frames + SET_LEDPARAM");
        for (n, p) in f[..7].iter().enumerate() {
            assert_eq!(p.len(), 65);
            assert_eq!(p[0], 0x00);
            assert_eq!(&p[1..5], &[0x0C, 0x00, 0x80, 0x01], "cmd, layer, 384 LE");
            assert_eq!(p[5] as usize, n, "frame number");
            assert_eq!(&p[6..8], &[0, 0]);
            assert_eq!(p[8], ones(&p[1..8]), "BIT7 checksum (ones complement)");
        }
        // Slot 0 = bytes 0..3 of the picture = frame 0, offset 0; slot 1 = bytes 3..6.
        assert_eq!(&f[0][9..15], &[1, 2, 3, 4, 5, 6]);
        assert!(f[0][15..].iter().all(|&b| b == 0));
        // LEDPARAM: mode 13, speed 4, brightness 4, option 0 (picture 1), rgb 0,200,200.
        let l = &f[7];
        assert_eq!(&l[1..9], &[0x07, 13, 4, 4, 0, 0, 200, 200]);
        assert_eq!(l[9], ones(&l[1..9]));
    }
    // Identical frame: nothing more is written.
    d.render(&frame_of(colors.clone())).unwrap();
    assert_eq!(writes(&fake).len(), 8);
    // A different frame within 2 s is held back (flash safety), not written.
    for c in colors.iter_mut().take(20).skip(2) {
        *c = Rgb { r: 9, g: 9, b: 9 };
    }
    d.render(&frame_of(colors)).unwrap();
    assert_eq!(writes(&fake).len(), 8, "pictures at least 2 s apart");
    // After 2 s the next pass writes the held picture.
    std::thread::sleep(std::time::Duration::from_millis(2100));
    d.flush_lighting().unwrap();
    assert_eq!(writes(&fake).len(), 16);
    assert_eq!(&writes(&fake)[8][9..18], &[1, 2, 3, 4, 5, 6, 9, 9, 9]);
}

#[test]
fn pk02_software_effects_never_become_pictures() {
    let mut s = forced();
    s.push(("realtime_direct", SettingValue::Bool(false)));
    let (mut d, fake) = pk02_driver(&s, vec![]);
    assert!(!apply(&mut d, effect("rainbow_wave", 50, 100, None)));
    for _ in 0..3 {
        d.render(&frame_of(vec![Rgb { r: 7, g: 7, b: 7 }; PK02_LEDS]))
            .unwrap();
    }
    assert!(
        fake.0.lock().features.is_empty(),
        "no write for software frames"
    );
    // Static and hardware effects keep working.
    assert!(apply(
        &mut d,
        LightingMode::Static {
            color: Rgb { r: 1, g: 2, b: 3 }
        }
    ));
    assert_eq!(fake.0.lock().features.len(), 1);
}

#[test]
fn pk02_realtime_direct_is_default_on_and_restores_on_exit() {
    // pk02 default: realtime on (0x0E verified), generic: off.
    let (mut d, fake) = pk02_driver(&forced(), vec![]);
    assert_eq!(d.info().max_fps, 25);
    // Hardware state first: it is what must come back.
    let c = Rgb { r: 10, g: 5, b: 0 };
    assert!(apply(&mut d, LightingMode::Static { color: c }));
    let hw_packet = fake.0.lock().features[0].clone();
    assert!(!apply(&mut d, effect("rainbow_wave", 50, 100, None)));
    let mut colors = vec![Rgb { r: 0, g: 0, b: 0 }; PK02_LEDS];
    colors.fill(Rgb { r: 100, g: 7, b: 0 });
    d.render(&frame_of(colors.clone())).unwrap();
    d.render(&frame_of(colors)).unwrap();
    {
        let f = fake.0.lock().features.clone();
        assert_eq!(f.len(), 4, "static, mode 21 once, then one 0x0E per frame");
        assert_eq!(&f[1][1..9], &[0x07, 21, 4, 4, 7, 0, 0, 0]);
        // The colour of one representative LED, not an average.
        for p in &f[2..] {
            assert_eq!(&p[1..5], &[0x0E, 100, 7, 0]);
            assert_eq!(p[8], ones(&p[1..8]));
        }
        assert_eq!(fake.0.lock().ident_requests, 0, "state known: no readback");
    }
    // Shutdown puts the selected hardware state back.
    d.shutdown();
    let f = fake.0.lock().features.clone();
    assert_eq!(f.len(), 5);
    assert_eq!(f[4], hw_packet);

    // Entering from an unknown state reads GET_LEDPARAM and restores that.
    let mut reply = vec![0u8; 65];
    reply[1..9].copy_from_slice(&[0x87, 13, 4, 4, 0, 0, 200, 200]);
    let (mut d, fake) = pk02_driver(&forced(), reply);
    assert!(!apply(&mut d, effect("rainbow_wave", 50, 100, None)));
    d.render(&frame_of(vec![Rgb { r: 7, g: 7, b: 7 }; PK02_LEDS]))
        .unwrap();
    assert_eq!(fake.0.lock().ident_requests, 1);
    d.shutdown();
    let f = fake.0.lock().features.clone();
    assert_eq!(&f[0][1..9], &[0x07, 21, 4, 4, 7, 0, 0, 0]);
    assert_eq!(&f.last().unwrap()[1..9], &[0x07, 13, 4, 4, 0, 0, 200, 200]);
    assert_eq!(f.last().unwrap()[9], ones(&f.last().unwrap()[1..9]));

    // Opt-out and generic: max_fps 1, no realtime.
    let mut s = forced();
    s.push(("realtime_direct", SettingValue::Bool(false)));
    let (d, _) = pk02_driver(&s, vec![]);
    assert_eq!(d.info().max_fps, 1);
    let (d, _) = pk02_driver(&[], vec![]);
    assert_eq!(d.info().max_fps, 1);
}

fn hue(t: f32) -> Rgb {
    let f = |n: f32| {
        let k = (n + t * 6.0) % 6.0;
        (255.0 * (1.0 - k.min(4.0 - k).clamp(0.0, 1.0))) as u8
    };
    Rgb {
        r: f(5.0),
        g: f(3.0),
        b: f(1.0),
    }
}

#[test]
fn pk02_realtime_wave_is_one_saturated_colour_not_grey() {
    let (mut d, fake) = pk02_driver(&forced(), vec![]);
    let z = &d.info().zones[0];
    assert!(z.realtime_whole);
    assert_eq!(z.led_info.len(), PK02_LEDS);
    assert_eq!(z.led_info[0].name, "Esc");
    // A rainbow wave across the keys: the average is grey, the central key is not.
    assert!(!apply(&mut d, effect("rainbow_wave", 50, 100, None)));
    let colors: Vec<Rgb> = (0..PK02_LEDS)
        .map(|i| hue(i as f32 / PK02_LEDS as f32))
        .collect();
    d.render(&frame_of(colors.clone())).unwrap();
    let f = fake.0.lock().features.clone();
    let p = f.last().unwrap();
    assert_eq!(p[1], 0x0E);
    let (r, g, b) = (p[2], p[3], p[4]);
    let spread = r.max(g).max(b) - r.min(g).min(b);
    assert!(spread >= 200, "saturated colour, got {r},{g},{b}");
    assert!(
        colors.iter().any(|c| (c.r, c.g, c.b) == (r, g, b)),
        "one LED's colour, not a mix"
    );
}

#[test]
fn led_info_length_is_validated() {
    // The generic profile declares none.
    let (d, _) = pk02_driver(&[], vec![]);
    assert_eq!(d.info().zones[0].led_info, [] as [zerorgb_core::LedInfo; 0]);
    assert!(!d.info().zones[0].realtime_whole);
    assert_eq!(
        d.info().device_type,
        Some(zerorgb_core::DeviceType::Keyboard)
    );
}

#[test]
fn ones_complement_oracle_differs_below_128() {
    // Documents why the checksum algorithm matters: for a small sum the two disagree.
    let b = [0x07, 0x01, 0x04, 0x01, 0x07, 10, 5, 0]; // sum 35
    assert_eq!(ones(&b), 0xDC);
    assert_eq!(checksum(&b), 0x1C);
}

#[test]
fn pk02_few_changed_keys_use_set_userpic_simple_wired() {
    let (mut d, fake) = pk02_driver(&forced(), vec![]);
    d.flush_lighting().unwrap();
    let base = vec![Rgb { r: 9, g: 8, b: 7 }; PK02_LEDS];
    d.render(&frame_of(base.clone())).unwrap();
    let count = |op: u8| fake.0.lock().features.iter().filter(|p| p[1] == op).count();
    assert_eq!(count(0x0C), 7, "first picture: the full upload");
    assert_eq!(count(0x14), 0);
    let select_writes = count(0x07);
    // Two keys change, at once (no 2 s wait): one 0x14 per key, no 0x0C, no mode write.
    let mut two = base.clone();
    two[0] = Rgb { r: 200, g: 1, b: 2 }; // Esc, slot 0
    two[1] = Rgb { r: 3, g: 4, b: 5 }; // `, slot 1
    d.render(&frame_of(two.clone())).unwrap();
    assert_eq!(count(0x0C), 7);
    assert_eq!(count(0x14), 2);
    assert_eq!(count(0x07), select_writes, "already in picture mode");
    let keys: Vec<Vec<u8>> = fake
        .0
        .lock()
        .features
        .iter()
        .filter(|p| p[1] == 0x14)
        .cloned()
        .collect();
    // [report id, 0x14, layer 0, slot, 0, 0, 0, 0, checksum, r, g, b]; BIT7 ones complement.
    assert_eq!(&keys[0][..4], &[0, 0x14, 0, 0]);
    assert_eq!(&keys[0][9..12], &[200, 1, 2]);
    assert_eq!(&keys[1][..4], &[0, 0x14, 0, 1]);
    assert_eq!(&keys[1][9..12], &[3, 4, 5]);
    for p in &keys {
        assert_eq!(&p[4..8], &[0, 0, 0, 0]);
        assert_eq!(p[8], ones(&p[1..8]));
    }
    {
        let pic = fake.0.lock().pic.clone();
        assert_eq!(&pic[..6], &[200, 1, 2, 3, 4, 5]);
    }
    // Another edit right away: again only the changed key.
    let mut three = two;
    three[2] = Rgb { r: 7, g: 7, b: 7 };
    d.render(&frame_of(three)).unwrap();
    assert_eq!(count(0x14), 3);
    assert_eq!(count(0x0C), 7);
    // 13 keys at once: the full upload (after the flash spacing).
    let mut many = base;
    for c in many.iter_mut().take(13) {
        *c = Rgb { r: 1, g: 1, b: 1 };
    }
    std::thread::sleep(std::time::Duration::from_millis(2100));
    d.render(&frame_of(many)).unwrap();
    assert_eq!(count(0x0C), 14);
    assert_eq!(count(0x14), 3);
}
