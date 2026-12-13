//! `plugins/royuan-keyboard` behind the 2.4 GHz receiver (3151:4011): the relay exchange.
//!
//! The receiver protocol facts (opcodes 0xF7 status, 0xF6 select target, 0xFC release, Bit7
//! checksum, `byte5` = accepts a command, `byte0` = reply waiting) come from the sharkfin
//! PROTOCOL.md and the vendor app; the simulator below models exactly that and nothing more.

use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use zerorgb_core::lighting::{EffectParams, LightingMode};
use zerorgb_core::settings::{DeviceSettings, SettingValue};
use zerorgb_core::transport::{HidDevice, HidDeviceInfo, TransportHandle, TransportInfo};
use zerorgb_core::{DeviceDriver, DriverFactory, LightingFrame, OpenedEndpoint, Rgb, PRIMARY_ROLE};
use zerorgb_plugin_host::PluginFactory;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Last {
    Nothing,
    Status,
    Reply,
}

/// The receiver + the keyboard behind it.
struct Rx {
    /// Every feature SET, report id first.
    log: Vec<Vec<u8>>,
    /// Packets that reached the keyboard.
    delivered: Vec<Vec<u8>>,
    dropped: usize,
    targeted: bool,
    last: Last,
    /// The receiver ever accepts a command (false = keyboard asleep).
    ready_enabled: bool,
    /// Status polls that answer "not ready" before it is ready (reset after every delivery).
    misses: usize,
    misses_left: usize,
    status_polls: usize,
    /// Keyboard answer waiting to be released, and polls before it shows as waiting.
    reply: Option<Vec<u8>>,
    wait_misses_left: usize,
    /// A relayed SET leaves an echo of its opcode in the receiver (seen on hardware).
    set_acks: bool,
    /// LEDPARAM the keyboard reports for 0x87.
    ledparam: [u8; 7],
}

impl Default for Rx {
    fn default() -> Self {
        Rx {
            log: vec![],
            delivered: vec![],
            dropped: 0,
            targeted: false,
            last: Last::Nothing,
            ready_enabled: true,
            misses: 0,
            misses_left: 0,
            status_polls: 0,
            reply: None,
            wait_misses_left: 0,
            set_acks: true,
            ledparam: [13, 4, 4, 0, 0, 200, 200],
        }
    }
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Rx>>);

struct FakeDev {
    info: HidDeviceInfo,
    rx: Fake,
}

impl HidDevice for FakeDev {
    fn info(&self) -> &HidDeviceInfo {
        &self.info
    }
    fn write(&mut self, _data: &[u8]) -> zerorgb_core::Result<usize> {
        panic!("the plugin never writes output reports")
    }
    fn send_feature_report(&mut self, data: &[u8]) -> zerorgb_core::Result<()> {
        let mut s = self.rx.0.lock();
        s.log.push(data.to_vec());
        match data[1] {
            0xF7 => s.last = Last::Status,
            0xF6 => {
                assert_eq!(data[2], 10, "relay target must be the keyboard");
                s.targeted = true;
                s.last = Last::Nothing;
            }
            0xFC => s.last = Last::Reply,
            0xF8 | 0xF0 | 0xF1 => {
                panic!("forbidden / unsupported receiver opcode {:#04x}", data[1])
            }
            _ => {
                s.last = Last::Nothing;
                if s.targeted {
                    s.targeted = false;
                    s.delivered.push(data.to_vec());
                    s.misses_left = s.misses;
                    if data[1] == 0x87 {
                        let mut r = vec![0u8; 64];
                        r[0] = 0x87;
                        let lp = s.ledparam;
                        r[1..8].copy_from_slice(&lp);
                        s.reply = Some(r);
                        s.wait_misses_left = 1;
                    } else if s.set_acks && data[1] < 0x80 {
                        let mut r = vec![0u8; 64];
                        r[0] = data[1];
                        s.reply = Some(r);
                        s.wait_misses_left = 1;
                    }
                } else {
                    s.dropped += 1;
                }
            }
        }
        Ok(())
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> zerorgb_core::Result<usize> {
        let mut s = self.rx.0.lock();
        let mut out = [0u8; 65];
        match s.last {
            Last::Status => {
                s.status_polls += 1;
                let ready = if !s.ready_enabled {
                    false
                } else if s.misses_left > 0 {
                    s.misses_left -= 1;
                    false
                } else {
                    true
                };
                let waiting = if s.reply.is_some() && s.wait_misses_left > 0 {
                    s.wait_misses_left -= 1;
                    false
                } else {
                    s.reply.is_some()
                };
                out[1] = u8::from(waiting);
                out[2] = 80; // battery
                out[6] = u8::from(ready);
                out[7] = 1;
            }
            Last::Reply => {
                if let Some(r) = s.reply.take() {
                    out[1..65].copy_from_slice(&r);
                }
            }
            Last::Nothing => {}
        }
        let n = out.len().min(buf.len());
        buf[..n].copy_from_slice(&out[..n]);
        Ok(n)
    }
    fn read_timeout(&mut self, _buf: &mut [u8], _t: i32) -> zerorgb_core::Result<usize> {
        Ok(0)
    }
}

fn plugin_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/royuan-keyboard")
}

fn driver(pid: u16, model: bool) -> (Box<dyn DeviceDriver>, Fake) {
    let fake = Fake::default();
    let info = HidDeviceInfo {
        path: "fake:royuan".into(),
        vendor_id: 0x3151,
        product_id: pid,
        usage_page: 0xFFFF,
        usage: 2,
        interface_number: 2,
        serial_number: Some("R1".into()),
        manufacturer: None,
        product: Some("2.4G Wireless Keyboard".into()),
    };
    let ep = OpenedEndpoint {
        role: PRIMARY_ROLE.into(),
        info: TransportInfo::Hid(info.clone()),
        handle: TransportHandle::Hid(Box::new(FakeDev {
            info,
            rx: fake.clone(),
        })),
    };
    let mut s = DeviceSettings::new();
    if model {
        s.insert("model".into(), SettingValue::Text("pk02".into()));
    }
    let f = PluginFactory::from_dir(&plugin_dir()).expect("plugin loads");
    (f.create(vec![ep], &s).expect("driver"), fake)
}

fn apply(d: &mut Box<dyn DeviceDriver>, mode: LightingMode) -> bool {
    let ok = d.apply_hardware_mode("keyboard", &mode).expect("apply");
    d.flush_lighting().expect("flush");
    ok
}

fn ones(bytes: &[u8]) -> u8 {
    0xFF - (bytes.iter().map(|&b| u32::from(b)).sum::<u32>() & 0xFF) as u8
}

fn cmds(rx: &Rx) -> Vec<u8> {
    rx.log.iter().map(|p| p[1]).collect()
}

fn static_mode(r: u8, g: u8, b: u8) -> LightingMode {
    LightingMode::Static {
        color: Rgb { r, g, b },
    }
}

#[test]
fn set_goes_through_status_target_payload() {
    let (mut d, fake) = driver(0x4011, true);
    assert!(apply(&mut d, static_mode(255, 128, 0)));
    let rx = fake.0.lock();
    assert_eq!(
        cmds(&rx),
        vec![0xF7, 0xF6, 0x07, 0xF7, 0xF7, 0xFC],
        "F7 poll, F6 0A, payload, then the acknowledgement is polled and released"
    );
    assert!(
        rx.reply.is_none(),
        "no acknowledgement left in the receiver"
    );
    assert_eq!(rx.dropped, 0);
    // Receiver opcodes carry the Bit7 ones-complement checksum; F6 carries its argument.
    assert_eq!(&rx.log[0][1..9], &[0xF7, 0, 0, 0, 0, 0, 0, 0xFF - 0xF7]);
    assert_eq!(
        &rx.log[1][1..9],
        &[0xF6, 10, 0, 0, 0, 0, 0, ones(&[0xF6, 10])]
    );
    // The keyboard packet is the usual one (PK02: BIT8 ones complement).
    let p = &rx.delivered[0];
    assert_eq!(&p[1..9], &[0x07, 0x01, 0x00, 0x04, 0x07, 255, 128, 0]);
    assert_eq!(p[9], ones(&p[1..9]));
}

#[test]
fn set_waits_until_the_receiver_accepts_a_command() {
    let (mut d, fake) = driver(0x4011, true);
    {
        let mut rx = fake.0.lock();
        rx.misses = 2;
        rx.misses_left = 2;
    }
    assert!(apply(&mut d, static_mode(1, 2, 3)));
    let rx = fake.0.lock();
    assert_eq!(
        cmds(&rx),
        vec![0xF7, 0xF7, 0xF7, 0xF6, 0x07, 0xF7, 0xF7, 0xFC]
    );
    assert_eq!(rx.status_polls, 5, "3 until ready, 2 for the acknowledgement");
    assert_eq!(rx.dropped, 0);
}

#[test]
fn wired_keyboard_is_untouched_by_the_relay() {
    let (mut d, fake) = driver(0x4010, true);
    assert!(apply(&mut d, static_mode(1, 2, 3)));
    assert_eq!(cmds(&fake.0.lock()), vec![0x07]);
}

#[test]
fn offline_keyboard_skips_writes_and_retries_later() {
    let (mut d, fake) = driver(0x4011, true);
    fake.0.lock().ready_enabled = false;
    assert!(apply(&mut d, static_mode(10, 20, 30)), "not an error");
    {
        let rx = fake.0.lock();
        assert_eq!(rx.status_polls, 5, "5 polls, then give up");
        assert!(rx.delivered.is_empty());
        assert!(
            !cmds(&rx).contains(&0xF6),
            "no target without a ready receiver"
        );
    }
    // Inside the retry window nothing is attempted at all.
    assert!(apply(&mut d, static_mode(40, 50, 60)));
    assert_eq!(fake.0.lock().status_polls, 5);

    // Keyboard wakes: the next flush writes the latest requested state, once.
    fake.0.lock().ready_enabled = true;
    std::thread::sleep(Duration::from_millis(2200));
    assert!(apply(&mut d, static_mode(40, 50, 60)));
    let rx = fake.0.lock();
    assert_eq!(rx.delivered.len(), 1);
    assert_eq!(&rx.delivered[0][6..9], &[40, 50, 60]);
    // An identical request is not written again.
    drop(rx);
    assert!(apply(&mut d, static_mode(40, 50, 60)));
    assert_eq!(fake.0.lock().delivered.len(), 1);
}

#[test]
fn offline_pending_state_is_flushed_when_the_keyboard_returns() {
    let (mut d, fake) = driver(0x4011, true);
    fake.0.lock().ready_enabled = false;
    assert!(apply(&mut d, static_mode(10, 20, 30)));
    fake.0.lock().ready_enabled = true;
    std::thread::sleep(Duration::from_millis(2200));
    // Nothing new requested: a bare flush retries the pending state.
    d.flush_lighting().unwrap();
    let rx = fake.0.lock();
    assert_eq!(rx.delivered.len(), 1);
    assert_eq!(&rx.delivered[0][6..9], &[10, 20, 30]);
}

fn frame_of(c: Rgb) -> LightingFrame {
    let mut f = LightingFrame::default();
    f.zones.insert("keyboard".into(), vec![c; 100]);
    f
}

fn software_effect() -> LightingMode {
    LightingMode::Effect {
        effect: "rainbow_wave".into(),
        params: EffectParams {
            speed: 50,
            brightness: 100,
            colors: vec![],
            reverse: false,
        },
    }
}

#[test]
fn get_exchange_and_realtime_over_the_receiver() {
    let (mut d, fake) = driver(0x4011, true);
    assert_eq!(
        d.info().max_fps,
        5,
        "one relayed SET costs >= 100 ms: realtime is capped"
    );
    assert!(!apply(&mut d, software_effect()));
    let c = Rgb { r: 100, g: 7, b: 0 };
    d.render(&frame_of(c)).unwrap();
    {
        let rx = fake.0.lock();
        let c = cmds(&rx);
        // Unknown state -> GET_LEDPARAM through the relay: F7, F6, 87, F7 (waiting), FC; then the
        // mode 21 select and the first colour, each as F7, F6, payload.
        assert_eq!(&c[..2], &[0xF7, 0xF6]);
        let get = c
            .iter()
            .position(|&x| x == 0x87)
            .expect("GET_LEDPARAM sent");
        assert_eq!(c[get - 1], 0xF6);
        let release = c.iter().position(|&x| x == 0xFC).expect("reply released");
        assert!(release > get && c[get + 1..release].iter().all(|&x| x == 0xF7));
        // The 0x87 request has the BIT7 checksum.
        let req = &rx.delivered[0];
        assert_eq!(req[1], 0x87);
        assert_eq!(req[8], 0x78);
        // Then mode 21 and one 0x0E.
        assert_eq!(&rx.delivered[1][1..9], &[0x07, 21, 4, 4, 7, 0, 0, 0]);
        assert_eq!(&rx.delivered[2][1..5], &[0x0E, 100, 7, 0]);
        assert_eq!(rx.dropped, 0);
    }
    // Same colour: nothing is sent. Another colour: exactly one more 0x0E.
    d.render(&frame_of(c)).unwrap();
    d.render(&frame_of(c)).unwrap();
    assert_eq!(fake.0.lock().delivered.len(), 3);
    d.render(&frame_of(Rgb { r: 1, g: 2, b: 3 })).unwrap();
    {
        let rx = fake.0.lock();
        assert_eq!(rx.delivered.len(), 4);
        assert_eq!(&rx.delivered[3][1..5], &[0x0E, 1, 2, 3]);
    }
    // Shutdown restores what the keyboard reported before mode 21 (through the relay too).
    d.shutdown();
    let rx = fake.0.lock();
    let last = rx.delivered.last().unwrap();
    assert_eq!(&last[1..9], &[0x07, 13, 4, 4, 0, 0, 200, 200]);
    assert_eq!(last[9], ones(&last[1..9]));
    assert_eq!(rx.dropped, 0);
}

#[test]
fn picture_frames_are_each_relayed() {
    let (mut d, fake) = driver(0x4011, true);
    // A pass that changed the zone without apply_mode is a per-key (Direct) mode: the frame becomes
    // a picture upload (7 SET_USERPIC + mode 13).
    d.flush_lighting().unwrap();
    d.render(&frame_of(Rgb { r: 9, g: 8, b: 7 })).unwrap();
    let rx = fake.0.lock();
    let c = cmds(&rx);
    assert_eq!(rx.delivered.len(), 8);
    assert!(rx.delivered[..7].iter().all(|p| p[1] == 0x0C));
    assert_eq!(&rx.delivered[7][1..9], &[0x07, 13, 4, 4, 0, 0, 200, 200]);
    assert_eq!(
        c.iter().filter(|&&x| x == 0xF6).count(),
        8,
        "one handshake per packet"
    );
    assert_eq!(rx.dropped, 0);
}

#[test]
fn stale_reply_is_drained_before_the_next_exchange() {
    let (mut d, fake) = driver(0x4011, true);
    {
        // A left-over acknowledgement (e.g. from another tool) is already waiting.
        let mut rx = fake.0.lock();
        let mut r = vec![0u8; 64];
        r[0] = 0x07;
        rx.reply = Some(r);
        rx.wait_misses_left = 0;
    }
    assert!(apply(&mut d, static_mode(5, 6, 7)));
    let rx = fake.0.lock();
    let c = cmds(&rx);
    assert_eq!(
        &c[..4],
        &[0xF7, 0xFC, 0xF7, 0xF6],
        "drain, then select the keyboard"
    );
    assert!(rx.reply.is_none());
    assert_eq!(rx.dropped, 0);
}

#[test]
fn set_without_acknowledgement_is_still_a_success() {
    let (mut d, fake) = driver(0x4011, true);
    fake.0.lock().set_acks = false;
    assert!(apply(&mut d, static_mode(1, 1, 1)));
    let rx = fake.0.lock();
    assert_eq!(rx.delivered.len(), 1);
    assert!(!cmds(&rx).contains(&0xFC));
}
