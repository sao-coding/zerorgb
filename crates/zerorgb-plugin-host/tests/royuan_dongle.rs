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
    /// LEDPARAM the keyboard reports for 0x87 (updated by every relayed SET_LEDPARAM).
    ledparam: [u8; 7],
    /// Fault injection for SET_USERPIC frames; each entry (a frame number) fires once, in order:
    /// the frame is lost (no store, no ack) / stored but not acknowledged / acknowledged with the
    /// previous frame's number / acknowledged but not stored.
    lose_frame: Vec<u8>,
    no_ack: Vec<u8>,
    stale_ack: Vec<u8>,
    silent_loss: Vec<u8>,
    /// SET_USERPIC_SIMPLE slots that are lost (once each, never acknowledged anyway).
    lose_key: Vec<u8>,
    /// The keyboard's stored user picture (384 bytes), written by 0x0C frames, read by 0x8C.
    kb_pic: Vec<u8>,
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
            kb_pic: vec![0; 384],
            lose_frame: vec![],
            no_ack: vec![],
            stale_ack: vec![],
            silent_loss: vec![],
            lose_key: vec![],
        }
    }
}

impl Rx {
    /// Packets that reached the keyboard, without the reads (GET opcodes are >= 0x80).
    fn sets(&self) -> Vec<Vec<u8>> {
        self.delivered
            .iter()
            .filter(|p| p[1] < 0x80)
            .cloned()
            .collect()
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
                    } else if data[1] == 0x8C {
                        let page = data[3] as usize;
                        let r = s.kb_pic[page * 64..page * 64 + 64].to_vec();
                        s.reply = Some(r);
                        s.wait_misses_left = 1;
                    } else if data[1] == 0x14 {
                        // SET_USERPIC_SIMPLE: stores one slot, never acknowledged (hardware).
                        let slot = data[3];
                        if let Some(i) = s.lose_key.iter().position(|&x| x == slot) {
                            s.lose_key.remove(i);
                        } else {
                            let at = slot as usize * 3;
                            s.kb_pic[at..at + 3].copy_from_slice(&data[9..12]);
                        }
                    } else if s.set_acks && data[1] < 0x80 {
                        if data[1] == 0x07 {
                            let mut lp = [0u8; 7];
                            lp.copy_from_slice(&data[2..9]);
                            s.ledparam = lp;
                        }
                        let mut ack = true;
                        let mut ack_frame = data[5];
                        if data[1] == 0x0C {
                            let f = data[5];
                            let take = |v: &mut Vec<u8>| {
                                v.iter()
                                    .position(|&x| x == f)
                                    .map(|i| v.remove(i))
                                    .is_some()
                            };
                            let mut store = true;
                            if take(&mut s.lose_frame) {
                                store = false;
                                ack = false;
                            } else if take(&mut s.silent_loss) {
                                store = false;
                            }
                            if take(&mut s.no_ack) {
                                ack = false;
                            }
                            if take(&mut s.stale_ack) {
                                ack_frame = f.saturating_sub(1).max(1);
                            }
                            if store {
                                let at = f as usize * 56;
                                for i in 0..56 {
                                    if at + i < 384 {
                                        s.kb_pic[at + i] = data[9 + i];
                                    }
                                }
                            }
                        }
                        if ack {
                            // The ack echoes the request header: opcode, layer, length, frame.
                            let mut r = vec![0u8; 64];
                            r[..5].copy_from_slice(&data[1..6]);
                            r[0] = data[1];
                            if data[1] == 0x0C {
                                r[4] = ack_frame;
                            }
                            s.reply = Some(r);
                            s.wait_misses_left = 1;
                        }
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
    assert_eq!(
        rx.status_polls, 5,
        "3 until ready, 2 for the acknowledgement"
    );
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
        assert_eq!(rx.delivered, [] as [std::vec::Vec<u8>; 0]);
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
    assert_eq!(rx.sets().len(), 1);
    assert_eq!(&rx.sets()[0][6..9], &[40, 50, 60]);
    drop(rx);
    // The write that found the keyboard again already is the re-apply: no second one follows.
    d.tick().unwrap();
    let rx = fake.0.lock();
    assert_eq!(rx.sets().len(), 1);
    // An identical request is not written again.
    drop(rx);
    assert!(apply(&mut d, static_mode(40, 50, 60)));
    assert_eq!(fake.0.lock().sets().len(), 1);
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
            values: Default::default(),
            smoothness: 8,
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
    // The stored picture is read and compared first (6 pages); the 7 frames go out in the same
    // pass only when it was cached already (it was not), so they follow with the next pass, then
    // the readback pass, then the mode select.
    assert_eq!(fake.0.lock().delivered.len(), 6);
    d.tick().unwrap();
    d.tick().unwrap();
    let rx = fake.0.lock();
    let c = cmds(&rx);
    assert!(rx.delivered[..6].iter().all(|p| p[1] == 0x8C));
    assert!(rx.delivered[6..13].iter().all(|p| p[1] == 0x0C));
    // 6 compare reads + 7 frames + 6 readback reads + mode 13
    assert_eq!(rx.delivered.len(), 6 + 7 + 6 + 1);
    assert_eq!(
        &rx.delivered.last().unwrap()[1..9],
        &[0x07, 13, 4, 4, 0, 0, 200, 200]
    );
    assert_eq!(
        c.iter().filter(|&&x| x == 0xF6).count(),
        20,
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

fn picture_deliveries(rx: &Rx) -> usize {
    rx.delivered.iter().filter(|p| p[1] == 0x0C).count()
}

/// Render the picture of `c` the way the host does for a per-key (Direct) zone and run the passes
/// that follow (the comparison read, then the write).
fn per_key(d: &mut Box<dyn DeviceDriver>, c: Rgb) {
    d.flush_lighting().unwrap();
    d.render(&frame_of(c)).unwrap();
    d.tick().unwrap();
    d.tick().unwrap();
}

#[test]
fn per_key_picture_is_written_after_the_keyboard_wakes() {
    let (mut d, fake) = driver(0x4011, true);
    fake.0.lock().ready_enabled = false;
    d.flush_lighting().unwrap();
    d.render(&frame_of(Rgb { r: 9, g: 8, b: 7 })).unwrap();
    {
        let rx = fake.0.lock();
        assert!(rx.delivered.is_empty(), "keyboard asleep: nothing sent");
    }
    // Still asleep: ticks poll the receiver only.
    d.tick().unwrap();
    assert_eq!(fake.0.lock().delivered, [] as [std::vec::Vec<u8>; 0]);
    // Wakes: the pending picture is compared, written and the picture mode selected.
    fake.0.lock().ready_enabled = true;
    for _ in 0..3 {
        d.tick().unwrap();
    }
    let rx = fake.0.lock();
    assert_eq!(picture_deliveries(&rx), 7);
    assert!(rx.kb_pic.contains(&9));
    assert_eq!(rx.ledparam[0], 13, "picture mode selected");
    assert_eq!(rx.dropped, 0);
}

#[test]
fn a_matching_picture_is_not_written_again() {
    // First session: the picture reaches the keyboard.
    let (mut d, fake) = driver(0x4011, true);
    per_key(&mut d, Rgb { r: 9, g: 8, b: 7 });
    let stored = {
        let rx = fake.0.lock();
        assert_eq!(picture_deliveries(&rx), 7);
        rx.kb_pic.clone()
    };
    // Second session (app restarted): the keyboard holds exactly this picture and is in mode 13.
    let (mut d2, fake2) = driver(0x4011, true);
    fake2.0.lock().kb_pic = stored;
    per_key(&mut d2, Rgb { r: 9, g: 8, b: 7 });
    let rx = fake2.0.lock();
    assert_eq!(picture_deliveries(&rx), 0, "no flash write");
    assert!(
        !rx.delivered.iter().any(|p| p[1] == 0x07),
        "already in picture mode: no LEDPARAM write either"
    );
    // A different picture is written.
    drop(rx);
    per_key(&mut d2, Rgb { r: 1, g: 2, b: 3 });
    assert_eq!(picture_deliveries(&fake2.0.lock()), 7);
}

#[test]
fn a_matching_picture_selects_the_picture_mode_when_needed() {
    let (mut d, fake) = driver(0x4011, true);
    per_key(&mut d, Rgb { r: 9, g: 8, b: 7 });
    let stored = fake.0.lock().kb_pic.clone();
    let (mut d2, fake2) = driver(0x4011, true);
    {
        let mut rx = fake2.0.lock();
        rx.kb_pic = stored;
        rx.ledparam = [1, 4, 4, 0, 5, 6, 7]; // static colour: not the picture mode
    }
    per_key(&mut d2, Rgb { r: 9, g: 8, b: 7 });
    let rx = fake2.0.lock();
    assert_eq!(picture_deliveries(&rx), 0);
    assert_eq!(rx.ledparam[0], 13);
}

#[test]
fn wake_applies_the_current_state_once() {
    let (mut d, fake) = driver(0x4011, true);
    assert!(apply(&mut d, static_mode(255, 128, 0)));
    assert_eq!(fake.0.lock().sets().len(), 1);
    // The keyboard goes to sleep: two status polls without "ready" mark it unreachable.
    fake.0.lock().ready_enabled = false;
    d.tick().unwrap();
    d.tick().unwrap();
    // Someone changed it meanwhile; it comes back.
    {
        let mut rx = fake.0.lock();
        rx.ready_enabled = true;
        rx.ledparam = [1, 4, 4, 0, 1, 2, 3];
    }
    d.tick().unwrap();
    {
        let rx = fake.0.lock();
        assert_eq!(rx.sets().len(), 2, "the state is written again");
        assert_eq!(&rx.sets()[1][2..4], &rx.sets()[0][2..4]);
        assert_eq!(&rx.sets()[1][6..9], &[255, 128, 0]);
    }
    d.tick().unwrap();
    d.tick().unwrap();
    assert_eq!(fake.0.lock().sets().len(), 2, "only once per wake");
}

#[test]
fn realtime_exit_restores_the_last_applied_state_not_the_pre_app_one() {
    let (mut d, fake) = driver(0x4011, true);
    // The keyboard shows something else when the app starts.
    fake.0.lock().ledparam = [1, 4, 4, 0, 5, 6, 7];
    assert!(apply(&mut d, static_mode(255, 128, 0)));
    assert!(!apply(&mut d, software_effect()));
    d.render(&frame_of(Rgb { r: 100, g: 7, b: 0 })).unwrap();
    assert_eq!(fake.0.lock().ledparam[0], 21, "realtime mode");
    d.shutdown();
    let rx = fake.0.lock();
    let last = rx.delivered.last().unwrap();
    assert_eq!(
        &last[6..9],
        &[255, 128, 0],
        "the static colour the user set"
    );
    assert_eq!(rx.ledparam[0], 1);
}

#[test]
fn realtime_exit_keeps_the_per_key_picture_mode() {
    let (mut d, fake) = driver(0x4011, true);
    fake.0.lock().ledparam = [1, 4, 4, 0, 5, 6, 7];
    per_key(&mut d, Rgb { r: 9, g: 8, b: 7 });
    let pictures = picture_deliveries(&fake.0.lock());
    assert_eq!(pictures, 7);
    assert!(!apply(&mut d, software_effect()));
    d.render(&frame_of(Rgb { r: 100, g: 7, b: 0 })).unwrap();
    assert_eq!(fake.0.lock().ledparam[0], 21);
    d.shutdown();
    let rx = fake.0.lock();
    assert_eq!(rx.ledparam[0], 13, "back to the picture mode");
    assert_eq!(
        picture_deliveries(&rx),
        7,
        "the picture is not written again"
    );
}

#[test]
fn read_direct_returns_the_keyboards_picture() {
    let (mut d, fake) = driver(0x4011, true);
    per_key(&mut d, Rgb { r: 9, g: 8, b: 7 });
    let _ = fake;
    let colours = d.read_direct("keyboard").unwrap().expect("per-key model");
    assert_ne!(colours, [] as [zerorgb_core::Rgb; 0]);
    assert!(colours.iter().all(|c| *c == Rgb { r: 9, g: 8, b: 7 }));
    // The generic profile has no picture to read.
    let (mut g, _) = driver(0x4011, false);
    assert_eq!(g.read_direct("keyboard").unwrap(), None);
}

#[test]
fn wired_and_wireless_share_one_device_identity() {
    let (wired, _) = driver(0x4010, true);
    let (wireless, _) = driver(0x4011, true);
    assert_eq!(wired.info().id, wireless.info().id);
    assert_eq!(
        wired.info().id.as_str(),
        "community.royuan-keyboard/keyboard"
    );
}

/// Frame numbers of the SET_USERPIC packets that reached the keyboard, in order.
fn frame_log(rx: &Rx) -> Vec<u8> {
    rx.delivered
        .iter()
        .filter(|p| p[1] == 0x0C)
        .map(|p| p[5])
        .collect()
}

/// Render the picture and run passes until the mode is selected (or give up after a while).
fn upload(d: &mut Box<dyn DeviceDriver>, fake: &Fake, c: Rgb) {
    d.flush_lighting().unwrap();
    d.render(&frame_of(c)).unwrap();
    for _ in 0..12 {
        d.tick().unwrap();
        if fake.0.lock().ledparam[0] == 13 && !fake.0.lock().kb_pic.iter().all(|&b| b == 0) {
            // let the verification pass finish too
            d.tick().unwrap();
            return;
        }
    }
}

#[test]
fn a_frame_without_ack_is_sent_again() {
    let (mut d, fake) = driver(0x4011, true);
    {
        let mut rx = fake.0.lock();
        rx.no_ack = vec![3];
        rx.stale_ack = vec![5];
    }
    upload(&mut d, &fake, Rgb { r: 9, g: 8, b: 7 });
    let rx = fake.0.lock();
    let log = frame_log(&rx);
    assert_eq!(
        log,
        vec![0, 1, 2, 3, 3, 4, 5, 5, 6],
        "frames 3 and 5 repeated once each"
    );
    assert_eq!(rx.ledparam[0], 13);
    assert!(rx.kb_pic.contains(&9));
}

#[test]
fn a_lost_frame_is_retried_up_to_three_times() {
    let (mut d, fake) = driver(0x4011, true);
    fake.0.lock().lose_frame = vec![2, 2];
    upload(&mut d, &fake, Rgb { r: 9, g: 8, b: 7 });
    let rx = fake.0.lock();
    assert_eq!(
        frame_log(&rx),
        vec![0, 1, 2, 2, 2, 3, 4, 5, 6],
        "third try gets through"
    );
    assert_eq!(rx.ledparam[0], 13);
}

#[test]
fn readback_repairs_only_the_frames_that_differ() {
    let (mut d, fake) = driver(0x4011, true);
    // Frame 4 is acknowledged but never stored (half-saved picture).
    fake.0.lock().silent_loss = vec![4];
    d.flush_lighting().unwrap();
    d.render(&frame_of(Rgb { r: 9, g: 8, b: 7 })).unwrap();
    for _ in 0..4 {
        d.tick().unwrap();
        if frame_log(&fake.0.lock()).len() >= 7 {
            break;
        }
    }
    {
        // All frames are out but the readback has not happened yet: no mode select, nothing recorded.
        let rx = fake.0.lock();
        assert_eq!(frame_log(&rx), vec![0, 1, 2, 3, 4, 5, 6]);
        assert!(
            !rx.sets().iter().any(|p| p[1] == 0x07),
            "mode 13 is not selected before the readback matches"
        );
    }
    for _ in 0..4 {
        d.tick().unwrap();
    }
    let rx = fake.0.lock();
    assert_eq!(
        frame_log(&rx),
        vec![0, 1, 2, 3, 4, 5, 6, 4],
        "only frame 4 is written again"
    );
    assert_eq!(rx.ledparam[0], 13, "selected after the readback matched");
    let want = {
        // The same picture written without faults.
        let (mut d2, f2) = driver(0x4011, true);
        upload(&mut d2, &f2, Rgb { r: 9, g: 8, b: 7 });
        let v = f2.0.lock().kb_pic.clone();
        v
    };
    assert_eq!(rx.kb_pic, want);
}

#[test]
fn a_picture_that_never_reads_back_stops_rewriting_flash() {
    let (mut d, fake) = driver(0x4011, true);
    // Frame 1 is stored wrong forever (every try is acknowledged and silently dropped).
    fake.0.lock().silent_loss = vec![1; 40];
    d.flush_lighting().unwrap();
    d.render(&frame_of(Rgb { r: 9, g: 8, b: 7 })).unwrap();
    for _ in 0..30 {
        d.tick().unwrap();
        std::thread::sleep(Duration::from_millis(120));
    }
    let n = {
        let rx = fake.0.lock();
        frame_log(&rx).len()
    };
    for _ in 0..5 {
        d.tick().unwrap();
    }
    assert_eq!(frame_log(&fake.0.lock()).len(), n, "no endless rewriting");
    assert!(n < 40, "bounded number of writes, got {n}");
}

#[test]
fn first_edit_is_immediate_later_edits_are_coalesced_by_the_flash_throttle() {
    let (mut d, fake) = driver(0x4011, true);
    upload(&mut d, &fake, Rgb { r: 9, g: 8, b: 7 });
    assert_eq!(
        frame_log(&fake.0.lock()).len(),
        7,
        "first picture: written at once"
    );
    // Two more edits right away: held back (flash), only the newest is written later.
    d.render(&frame_of(Rgb { r: 4, g: 5, b: 6 })).unwrap();
    d.render(&frame_of(Rgb { r: 1, g: 2, b: 3 })).unwrap();
    d.tick().unwrap();
    d.tick().unwrap();
    assert_eq!(frame_log(&fake.0.lock()).len(), 7, "inside the 2 s window");
    std::thread::sleep(Duration::from_millis(2100));
    for _ in 0..4 {
        d.tick().unwrap();
    }
    let rx = fake.0.lock();
    assert_eq!(
        frame_log(&rx).len(),
        14,
        "one more upload, the newest picture"
    );
    assert!(!rx.kb_pic.contains(&4), "the middle edit was never written");
    assert!(rx.kb_pic.contains(&1) && rx.kb_pic.contains(&2));
    assert_eq!(rx.ledparam[0], 13);
}

/// A frame like `frame_of(base)` with the first `n` LEDs (counted in zone order) set to `c`.
fn frame_with(base: Rgb, n: usize, c: Rgb) -> LightingFrame {
    let mut f = LightingFrame::default();
    let mut v = vec![base; 100];
    for x in v.iter_mut().take(n) {
        *x = c;
    }
    f.zones.insert("keyboard".into(), v);
    f
}

fn simple_log(rx: &Rx) -> Vec<Vec<u8>> {
    rx.delivered
        .iter()
        .filter(|p| p[1] == 0x14)
        .cloned()
        .collect()
}

const BASE: Rgb = Rgb { r: 9, g: 8, b: 7 };
const RED: Rgb = Rgb { r: 250, g: 1, b: 2 };

#[test]
fn few_changed_keys_are_sent_one_by_one_without_ack_or_throttle() {
    let (mut d, fake) = driver(0x4011, true);
    upload(&mut d, &fake, BASE);
    let (full_frames, sets_before) = {
        let rx = fake.0.lock();
        (frame_log(&rx).len(), rx.sets().len())
    };
    assert_eq!(full_frames, 7);
    // Three keys change: three 0x14, then the readback, no 0x0C and no mode write (already 13).
    d.render(&frame_with(BASE, 3, RED)).unwrap();
    d.tick().unwrap();
    d.tick().unwrap();
    {
        let rx = fake.0.lock();
        let simple = simple_log(&rx);
        assert_eq!(simple.len(), 3);
        for p in &simple {
            assert_eq!(&p[9..12], &[250, 1, 2]);
            assert_eq!(p[2], 0, "layer 0");
            assert_eq!(p[8], ones(&p[1..8]), "BIT7 ones complement");
            assert_eq!(&p[4..8], &[0, 0, 0, 0], "bytes 3..6 are zero");
        }
        assert_eq!(frame_log(&rx).len(), 7, "no new 0x0C frames");
        assert_eq!(
            rx.sets().len(),
            sets_before + 3,
            "nothing but the 0x14 packets: no mode write"
        );
        assert_eq!(rx.ledparam[0], 13);
        let lit = rx.kb_pic.chunks(3).filter(|c| *c == [250, 1, 2]).count();
        assert_eq!(lit, 3);
        assert_eq!(rx.dropped, 0);
    }
    // Another small edit right away is not held back by the 2 s flash spacing.
    d.render(&frame_with(BASE, 5, RED)).unwrap();
    d.tick().unwrap();
    d.tick().unwrap();
    let rx = fake.0.lock();
    assert_eq!(simple_log(&rx).len(), 3 + 2, "two more keys");
    assert_eq!(frame_log(&rx).len(), 7);
    assert_eq!(rx.kb_pic.chunks(3).filter(|c| *c == [250, 1, 2]).count(), 5);
}

#[test]
fn many_changed_keys_use_the_full_acked_upload() {
    let (mut d, fake) = driver(0x4011, true);
    upload(&mut d, &fake, BASE);
    std::thread::sleep(Duration::from_millis(2100));
    // 13 keys: more than the per key limit.
    d.render(&frame_with(BASE, 13, RED)).unwrap();
    for _ in 0..4 {
        d.tick().unwrap();
    }
    let rx = fake.0.lock();
    assert_eq!(simple_log(&rx), [] as [std::vec::Vec<u8>; 0]);
    assert_eq!(frame_log(&rx).len(), 14);
    assert_eq!(
        rx.kb_pic.chunks(3).filter(|c| *c == [250, 1, 2]).count(),
        13
    );
}

#[test]
fn per_key_readback_that_disagrees_falls_back_to_the_full_upload() {
    let (mut d, fake) = driver(0x4011, true);
    upload(&mut d, &fake, BASE);
    // The keyboard loses one of the two key packets.
    d.render(&frame_with(BASE, 2, RED)).unwrap();
    // Which slot did the plugin send first? Lose that one in the keyboard before it arrives:
    // simulate by removing it from the picture again after the burst.
    let slot = simple_log(&fake.0.lock())[0][3] as usize;
    {
        let mut rx = fake.0.lock();
        let at = slot * 3;
        rx.kb_pic[at..at + 3].copy_from_slice(&[9, 8, 7]);
    }
    for _ in 0..6 {
        d.tick().unwrap();
    }
    let rx = fake.0.lock();
    assert_eq!(
        frame_log(&rx).len(),
        14,
        "the whole picture is uploaded after the disagreement"
    );
    assert_eq!(rx.kb_pic.chunks(3).filter(|c| *c == [250, 1, 2]).count(), 2);
    assert_eq!(rx.ledparam[0], 13);
}

#[test]
fn per_key_edit_selects_the_picture_mode_when_the_keyboard_is_elsewhere() {
    let (mut d, fake) = driver(0x4011, true);
    upload(&mut d, &fake, BASE);
    // Someone switched the keyboard to a static colour (and the plugin learns it by a wake).
    {
        let mut rx = fake.0.lock();
        rx.ledparam = [1, 4, 4, 0, 5, 6, 7];
        rx.ready_enabled = false;
    }
    d.tick().unwrap();
    d.tick().unwrap();
    fake.0.lock().ready_enabled = true;
    d.render(&frame_with(BASE, 2, RED)).unwrap();
    for _ in 0..8 {
        d.tick().unwrap();
    }
    let rx = fake.0.lock();
    assert_eq!(rx.ledparam[0], 13, "picture mode selected");
    assert_eq!(rx.kb_pic.chunks(3).filter(|c| *c == [250, 1, 2]).count(), 2);
}
