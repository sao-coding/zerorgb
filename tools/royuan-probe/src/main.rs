//! royuan-probe: hardware probe for Royuan keyboards (VID 0x3151, PID 0x4010 / 0x4011, HID
//! interface 2). Every subcommand only sends the commands it documents; the bootloader and OLED
//! boot commands are never sent. See docs/hardware/royuan-keyboard.md.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use hidapi::{HidApi, HidDevice};
use royuan_probe::{
    dongle_pids_from_manifest, find_u16, from_hex, get_request, get_userpic_request, hex, hue_rgb,
    parse_csv_keys, parse_ledparam, parse_rf_link, parse_rf_status, pic_buffer, rf_packet,
    set_direct, set_ledparam, set_userpic_frames, set_userpic_simple, userpic_option, Algo,
    LedParam, Packet, Pos, RfStatus, CMD_GET_LEDPARAM, CMD_GET_REV, CMD_GET_USERPIC, CMD_RF_LINK,
    CMD_RF_RELEASE, CMD_RF_STATUS, CMD_RF_TARGET, DONGLE_PIDS, FORBIDDEN, INTERFACE, MAX_SPEED,
    MODE_SCREEN_COLOR, MODE_USERPIC, NORMAL, PIC_READ_PAGES, PIC_SLOTS, PIDS, RF_GAP_MS, RF_POLLS,
    RF_POLL_MS, RF_TARGET_KEYBOARD, VID,
};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

const MIN_GAP: Duration = Duration::from_millis(100);
const DIRECT_GAP: Duration = Duration::from_millis(40);
const PIC_CSV: &str = include_str!("../../../plugins/royuan-keyboard/layouts/pk02.csv");
const PLUGIN_TOML: &str = include_str!("../../../plugins/royuan-keyboard/plugin.toml");

#[derive(Parser)]
#[command(
    version,
    about = "Probe a Royuan keyboard (3151:4010 / 3151:4011, interface 2)"
)]
struct Args {
    /// Product id to open when both a wired keyboard and a dongle are present (hex).
    #[arg(long, global = true, value_parser = parse_hex)]
    pid: Option<u16>,
    /// Checksum algorithm for every packet except the explicit tests.
    #[arg(long, global = true, value_enum, default_value = "ones")]
    checksum: AlgoArg,
    /// Relay every keyboard packet through the 2.4 GHz receiver handshake (0xF7 / 0xF6 / 0xFC).
    /// auto = on for the receiver pids (0x4011 and the dongle rules of plugin.toml).
    #[arg(long, global = true, value_enum, default_value = "auto")]
    relay: RelayArg,
    /// Receiver delay in ms between the relay packets (target select, payload, ack poll).
    /// The vendor app uses 5-10 ms for some steps; default 70 ms.
    #[arg(long, global = true, default_value_t = RF_GAP_MS)]
    rf_gap_ms: u64,
    /// Extra wait in ms after a relayed SET before the receiver is polled for its acknowledgement.
    #[arg(long, global = true, default_value_t = 0)]
    rf_settle_ms: u64,
    /// Status polls after a relayed SET looking for its acknowledgement (0 = do not look).
    #[arg(long, global = true, default_value_t = 3)]
    rf_ack_polls: usize,
    /// Print every 0xF7 status and every drained reply.
    #[arg(long, global = true)]
    rf_trace: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum RelayArg {
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum AlgoArg {
    /// 0xFF - (sum & 0xFF)
    Ones,
    /// OpenRGB legacy NextPowerOfTwo
    Npot,
}

impl AlgoArg {
    fn algo(self) -> Algo {
        match self {
            AlgoArg::Ones => Algo::OnesComplement,
            AlgoArg::Npot => Algo::NextPowerOfTwo,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Enumerate matching devices (no traffic).
    List,
    /// Receiver only, read-only: send 0xF7 (status) and 0xFB (link state) and print them decoded.
    RfStatus,
    /// Send ONE SET_LEDPARAM (static colour), hold it, then restore the original. Prints every
    /// 0xF7 status and every reply drained from the receiver (use with --relay on).
    RawSet {
        #[arg(long, value_parser = parse_rgb, default_value = "ff0000")]
        rgb: [u8; 3],
        #[arg(long, default_value_t = 4)]
        brightness: u8,
        /// Hold the colour this many seconds.
        #[arg(long, default_value_t = 10)]
        secs: u64,
    },
    /// Test SET_USERPIC_SIMPLE (0x14): set ONE key of picture 1 (layer 0) and watch. Reads the
    /// stored picture before and after (that shows whether it was stored), holds, then writes the
    /// old colour back with the same command. Use --no-restore plus a power cycle to see whether the
    /// key persists. Unverified command: the plugin does not use it.
    KeySet {
        /// Matrix slot 0..127 (the `slot` column of pk02.csv, e.g. Esc = 0).
        #[arg(long)]
        slot: u8,
        #[arg(long, value_parser = parse_rgb, default_value = "ff0000")]
        rgb: [u8; 3],
        #[arg(long, default_value_t = 0)]
        layer: u8,
        /// Select the picture mode (mode 13, picture 1) first so the key is visible.
        #[arg(long)]
        select: bool,
        /// Seconds to hold the new colour (look at the keyboard).
        #[arg(long, default_value_t = 8)]
        secs: u64,
        /// Leave the new colour (and the mode) in place, e.g. for a power cycle test.
        #[arg(long)]
        no_restore: bool,
    },
    /// Read-only: send GET_REV (0x80), print the raw reply and search it for the device id.
    Ident {
        /// Value to search for in the reply (PK02 wired = 1034 = 0x040A).
        #[arg(long, default_value_t = 1034)]
        id: u16,
    },
    /// Send GET_LEDPARAM (0x87) with a BIT8 ones-complement checksum and with none; print both.
    ReadLedparam,
    /// Settle the checksum algorithm with two static SET_LEDPARAM writes, then restore.
    ChecksumTest,
    /// Mode 21 + a 0x0E stream every 40 ms; restores the original LEDPARAM afterwards.
    Direct {
        #[arg(long, value_parser = parse_rgb, default_value = "ff0000")]
        rgb: [u8; 3],
        #[arg(long, default_value_t = 5)]
        secs: u64,
        /// Cycle the hue instead of a fixed colour.
        #[arg(long)]
        cycle: bool,
    },
    /// Write a user picture (picture 1) and select mode 13. Saves the old picture first.
    Pic {
        #[arg(long)]
        slot: Option<usize>,
        #[arg(long, value_parser = parse_rgb, default_value = "ff0000")]
        rgb: [u8; 3],
        /// Light every slot.
        #[arg(long)]
        all: bool,
        /// Light the slots of pk02.csv one by one, 1.5 s each (one flash write per key!).
        #[arg(long)]
        walk: bool,
        #[arg(long, default_value_t = 0)]
        from: usize,
        #[arg(long, default_value_t = 127)]
        to: usize,
        /// Backup file written before the first write.
        #[arg(long, default_value = "royuan-pic-backup.txt")]
        backup: PathBuf,
        /// Write without a backup of the current picture (not recommended).
        #[arg(long)]
        no_backup: bool,
        /// Write a backup file back (picture and LEDPARAM) and do nothing else.
        #[arg(long, value_name = "FILE", conflicts_with_all = ["slot", "all", "walk"])]
        restore: Option<PathBuf>,
    },
}

fn parse_hex(s: &str) -> Result<u16, String> {
    u16::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|e| e.to_string())
}

fn parse_rgb(s: &str) -> Result<[u8; 3], String> {
    royuan_probe::parse_rgb(s)
}

struct Kbd {
    dev: HidDevice,
    last: Instant,
    /// Packets go through the receiver relay exchange.
    relay: bool,
    pid: u16,
    gap_ms: u64,
    settle_ms: u64,
    ack_polls: usize,
    trace: bool,
    /// Relayed SETs that were acknowledged by an echo of their opcode / not.
    acked: u32,
    unacked: u32,
}

fn is_dongle(pid: u16) -> bool {
    DONGLE_PIDS.contains(&pid) || dongle_pids_from_manifest(PLUGIN_TOML).contains(&pid)
}

impl Kbd {
    fn open(api: &HidApi, pid: Option<u16>, relay: RelayArg, a: &Args) -> Result<Kbd> {
        let info = api
            .device_list()
            .find(|d| {
                d.vendor_id() == VID
                    && PIDS.contains(&d.product_id())
                    && pid.is_none_or(|p| p == d.product_id())
                    && d.interface_number() == INTERFACE
            })
            .context("no 3151:4010/4011 interface 2 found (try `list`)")?;
        eprintln!(
            "opening {:04x}:{:04x} interface {} usage {:04x}:{:04x} {}",
            info.vendor_id(),
            info.product_id(),
            info.interface_number(),
            info.usage_page(),
            info.usage(),
            info.product_string().unwrap_or("?")
        );
        let pid = info.product_id();
        let relay = match relay {
            RelayArg::Auto => is_dongle(pid),
            RelayArg::On => true,
            RelayArg::Off => false,
        };
        eprintln!(
            "relay {}",
            if relay {
                "on (receiver handshake before every packet)"
            } else {
                "off"
            }
        );
        Ok(Kbd {
            dev: info.open_device(api)?,
            last: Instant::now().checked_sub(Duration::from_secs(1)).unwrap(),
            relay,
            pid,
            gap_ms: a.rf_gap_ms,
            settle_ms: a.rf_settle_ms,
            ack_polls: a.rf_ack_polls,
            trace: a.rf_trace,
            acked: 0,
            unacked: 0,
        })
    }

    /// One feature SET, no relay handling.
    fn raw_send(&mut self, p: &Packet) -> Result<()> {
        if FORBIDDEN.contains(&p[0]) {
            bail!("refusing to send forbidden command {:#04x}", p[0]);
        }
        let mut buf = [0u8; 65];
        buf[1..].copy_from_slice(p);
        let r = self.dev.send_feature_report(&buf);
        self.last = Instant::now();
        r.with_context(|| format!("send_feature_report cmd {:#04x}", p[0]))
    }

    /// 0xF7 status poll.
    fn rf_status(&mut self) -> Result<RfStatus> {
        self.raw_send(&rf_packet(CMD_RF_STATUS, None))?;
        let rep = self.get()?;
        if self.trace {
            eprintln!("  F7 {}", hex(&rep[..8]));
        }
        Ok(parse_rf_status(&rep))
    }

    /// Release the reply the receiver holds (0xFC) and read it.
    fn rf_release(&mut self) -> Result<Packet> {
        self.raw_send(&rf_packet(CMD_RF_RELEASE, None))?;
        let rep = self.get()?;
        if self.trace {
            eprintln!("  FC reply {}", hex(&rep[..16]));
        }
        Ok(rep)
    }

    /// Drain every reply the receiver still holds (a SET leaves an acknowledgement behind), so a
    /// later GET cannot read a stale one. Returns how many were drained.
    fn rf_drain(&mut self) -> Result<usize> {
        let mut n = 0;
        for _ in 0..4 {
            if !self.rf_status()?.waiting {
                break;
            }
            let rep = self.rf_release()?;
            eprintln!("drained stale reply: {}", hex(&rep[..16]));
            n += 1;
        }
        Ok(n)
    }

    /// After a relayed SET: look for its acknowledgement and drain it.
    fn rf_ack(&mut self, opcode: u8) -> Result<()> {
        sleep(Duration::from_millis(self.settle_ms));
        for i in 0..self.ack_polls {
            if self.rf_status()?.waiting {
                let rep = self.rf_release()?;
                let echo = rep[0] == opcode;
                if echo {
                    self.acked += 1;
                } else {
                    self.unacked += 1;
                }
                if self.trace || !echo {
                    eprintln!(
                        "ack for {opcode:#04x}: {} ({})",
                        hex(&rep[..16]),
                        if echo {
                            "echoes the opcode"
                        } else {
                            "NOT an opcode echo"
                        }
                    );
                }
                return Ok(());
            }
            if i + 1 < self.ack_polls {
                sleep(Duration::from_millis(self.gap_ms));
            }
        }
        if self.ack_polls > 0 {
            self.unacked += 1;
            if self.trace {
                eprintln!("no acknowledgement seen for {opcode:#04x}");
            }
        }
        Ok(())
    }

    /// Poll 0xF7 until `want` holds (RF_POLLS x RF_POLL_MS).
    fn rf_wait(&mut self, want: fn(&RfStatus) -> bool) -> Result<Option<RfStatus>> {
        for i in 0..RF_POLLS {
            let st = self.rf_status()?;
            if want(&st) {
                return Ok(Some(st));
            }
            if i + 1 < RF_POLLS {
                sleep(Duration::from_millis(RF_POLL_MS));
            }
        }
        Ok(None)
    }

    /// Steps 1 and 2 of a relayed exchange: wait until the receiver accepts a command, then
    /// select the keyboard.
    fn rf_begin(&mut self) -> Result<()> {
        self.rf_drain()?;
        if self.rf_wait(|s| s.ready)?.is_none() {
            bail!("receiver does not accept a command to relay (keyboard off or asleep?)");
        }
        self.raw_send(&rf_packet(CMD_RF_TARGET, Some(RF_TARGET_KEYBOARD)))?;
        sleep(Duration::from_millis(self.gap_ms));
        Ok(())
    }

    fn send_gap(&mut self, p: &Packet, gap: Duration) -> Result<()> {
        if FORBIDDEN.contains(&p[0]) {
            bail!("refusing to send forbidden command {:#04x}", p[0]);
        }
        if self.relay {
            self.rf_begin()?;
            self.raw_send(p)?;
            sleep(Duration::from_millis(self.gap_ms));
            if p[0] < 0x80 {
                // SET opcodes: the receiver keeps an acknowledgement for them.
                self.rf_ack(p[0])?;
            }
            return Ok(());
        }
        let el = self.last.elapsed();
        if el < gap {
            sleep(gap.checked_sub(el).unwrap());
        }
        self.raw_send(p)
    }

    fn send(&mut self, p: &Packet) -> Result<()> {
        self.send_gap(p, MIN_GAP)
    }

    /// GET_REPORT feature, report id 0. Returns the 64 data bytes.
    fn get(&mut self) -> Result<Packet> {
        let mut buf = [0u8; 65];
        let n = self
            .dev
            .get_feature_report(&mut buf)
            .context("get_feature_report")?;
        let mut out = [0u8; 64];
        let avail = n.saturating_sub(1).min(64);
        out[..avail].copy_from_slice(&buf[1..=avail]);
        Ok(out)
    }

    fn request(&mut self, p: &Packet) -> Result<Packet> {
        if self.relay {
            // send, poll 0xF7 until a reply waits, release it with 0xFC, read it.
            self.send(p)?;
            if self.rf_wait(|s| s.waiting)?.is_none() {
                bail!("the keyboard did not answer through the receiver");
            }
            let rep = self.rf_release()?;
            return Ok(rep);
        }
        self.send(p)?;
        // OpenRGB's Royuan readback: poll up to 5 times, 80 ms apart.
        let mut last = [0u8; 64];
        for _ in 0..5 {
            sleep(Duration::from_millis(80));
            last = self.get()?;
            if last[0] == p[0] {
                break;
            }
        }
        Ok(last)
    }
}

/// A reply counts as valid when it echoes the command and differs from our request (a device that
/// ignored a bad request may just hand back the request buffer).
fn valid_reply(req: &Packet, reply: &Packet, cmd: u8) -> bool {
    reply[0] == cmd && reply != req
}

fn read_ledparam(k: &mut Kbd, algo: Algo) -> Result<(LedParam, Packet, &'static str)> {
    for (name, pos) in [
        ("BIT7", Pos::Bit7),
        ("BIT8", Pos::Bit8),
        ("none", Pos::None),
    ] {
        let req = get_request(CMD_GET_LEDPARAM, &[], pos, algo);
        let rep = k.request(&req)?;
        if valid_reply(&req, &rep, CMD_GET_LEDPARAM) {
            if let Some(l) = parse_ledparam(&rep) {
                return Ok((l, rep, name));
            }
        }
    }
    bail!("no valid GET_LEDPARAM reply with either checksum position")
}

fn show(l: LedParam) -> String {
    format!(
        "mode {} speed_raw {} brightness {} option {:#04x} rgb {:02x}{:02x}{:02x}",
        l.mode, l.speed_raw, l.brightness, l.option, l.rgb[0], l.rgb[1], l.rgb[2]
    )
}

/// The stored picture (layer 0, 6 raw pages of 64 bytes = 384 bytes), as the relay or wired GETs
/// return it.
fn read_pic(k: &mut Kbd) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(PIC_READ_PAGES * 64);
    for page in 0..PIC_READ_PAGES {
        let rep = k.request(&get_userpic_request(page as u8))?;
        out.extend_from_slice(&rep);
    }
    Ok(out)
}

fn restore_ledparam(k: &mut Kbd, orig: LedParam, algo: Algo) -> Result<()> {
    eprintln!("restoring LEDPARAM: {}", show(orig));
    k.send(&set_ledparam(&orig, algo))
}

fn main() -> Result<()> {
    let args = Args::parse();
    let algo = args.checksum.algo();
    let api = HidApi::new()?;
    if let Cmd::List = args.cmd {
        let mut n = 0;
        for d in api
            .device_list()
            .filter(|d| d.vendor_id() == VID && PIDS.contains(&d.product_id()))
        {
            n += 1;
            println!(
                "{:04x}:{:04x} interface {} usage {:04x}:{:04x} serial {:?} product {:?} path {}{}",
                d.vendor_id(),
                d.product_id(),
                d.interface_number(),
                d.usage_page(),
                d.usage(),
                d.serial_number().unwrap_or(""),
                d.product_string().unwrap_or(""),
                d.path().to_string_lossy(),
                if d.interface_number() == INTERFACE {
                    "   <- lighting interface"
                } else {
                    ""
                }
            );
        }
        if n == 0 {
            println!("no 3151:4010 / 3151:4011 device found");
        }
        return Ok(());
    }
    let mut k = Kbd::open(&api, args.pid, args.relay, &args)?;
    match args.cmd {
        Cmd::List => unreachable!(),
        Cmd::RfStatus => {
            if !is_dongle(k.pid) {
                println!(
                    "note: {:04x}:{:04x} is not a known receiver; the replies below may be meaningless",
                    VID, k.pid
                );
            }
            let req = rf_packet(CMD_RF_STATUS, None);
            k.raw_send(&req)?;
            let rep = k.get()?;
            let s = parse_rf_status(&rep);
            println!("0xF7 request {}", hex(&req[..10]));
            println!("0xF7 reply   {}", hex(&rep[..16]));
            println!(
                "  relayed reply waiting (byte 0): {}\n  battery % (byte 1): {}\n  keyboard flag (byte 3): {} (doc: 0 = online, unverified)\n  accepts a command to relay (byte 5): {}\n  targets (byte 6): {} (1 keyboard / 2 mouse / 3 both)",
                s.waiting, s.battery, s.flag, s.ready, s.targets
            );
            let req = rf_packet(CMD_RF_LINK, None);
            k.raw_send(&req)?;
            let rep = k.get()?;
            println!("0xFB request {}", hex(&req[..10]));
            println!("0xFB reply   {}", hex(&rep[..16]));
            match parse_rf_link(&rep) {
                Some(true) => println!("  link: online"),
                Some(false) => println!("  link: offline"),
                None => println!("  link: unrecognised pattern (expected 00 64 0x 01 00)"),
            }
        }
        Cmd::RawSet {
            rgb,
            brightness,
            secs,
        } => {
            k.trace = true;
            let (orig, _, _) = read_ledparam(&mut k, algo)
                .context("cannot read the original state, not changing anything")?;
            println!("original: {}", show(orig));
            let p = LedParam {
                mode: 1,
                speed_raw: MAX_SPEED,
                brightness,
                option: NORMAL,
                rgb,
            };
            let pkt = set_ledparam(&p, algo);
            println!("sending SET_LEDPARAM {}", hex(&pkt[..10]));
            k.send(&pkt)?;
            println!("sent; acked {} unacked {}", k.acked, k.unacked);
            // What does the keyboard report now?
            match read_ledparam(&mut k, algo) {
                Ok((now, _, _)) => println!(
                    "readback: {} -> {}",
                    show(now),
                    if now.mode == p.mode && now.rgb == p.rgb {
                        "APPLIED"
                    } else {
                        "not applied"
                    }
                ),
                Err(e) => println!("readback failed: {e:#}"),
            }
            println!("holding {secs} s (look at the keyboard); receiver status each second:");
            for _ in 0..secs {
                sleep(Duration::from_secs(1));
                if k.relay {
                    let s = k.rf_status()?;
                    println!("  waiting {} ready {} flag {}", s.waiting, s.ready, s.flag);
                    if s.waiting {
                        let r = k.rf_release()?;
                        println!("  drained {}", hex(&r[..16]));
                    }
                }
            }
            restore_ledparam(&mut k, orig, algo)?;
            println!("restored; acked {} unacked {}", k.acked, k.unacked);
        }
        Cmd::KeySet {
            slot,
            rgb,
            layer,
            select,
            secs,
            no_restore,
        } => {
            if slot as usize >= PIC_SLOTS {
                bail!("slot must be 0..{}", PIC_SLOTS - 1);
            }
            k.trace = true;
            let (orig, _, _) = read_ledparam(&mut k, algo)
                .context("cannot read the original state, not changing anything")?;
            println!("original LEDPARAM: {}", show(orig));
            let before = read_pic(&mut k)?;
            let at = slot as usize * 3;
            println!(
                "slot {slot} before: {:02x}{:02x}{:02x} (stored picture, {} bytes read)",
                before[at],
                before[at + 1],
                before[at + 2],
                before.len()
            );
            if select {
                let sel = LedParam {
                    mode: MODE_USERPIC,
                    speed_raw: MAX_SPEED,
                    brightness: 4,
                    option: userpic_option(1),
                    rgb: [0, 200, 200],
                };
                k.send(&set_ledparam(&sel, algo))?;
                sleep(Duration::from_millis(500));
            }
            let t0 = Instant::now();
            k.send(&set_userpic_simple(layer, slot, rgb, algo))?;
            println!(
                "sent SET_USERPIC_SIMPLE slot {slot} -> {:02x}{:02x}{:02x} in {} ms (acked {} unacked {})",
                rgb[0],
                rgb[1],
                rgb[2],
                t0.elapsed().as_millis(),
                k.acked,
                k.unacked
            );
            sleep(Duration::from_millis(300));
            let after = read_pic(&mut k)?;
            println!(
                "slot {slot} after:  {:02x}{:02x}{:02x}",
                after[at],
                after[at + 1],
                after[at + 2]
            );
            let others: Vec<usize> = (0..before.len().min(after.len()))
                .filter(|&i| !(at..at + 3).contains(&i) && before[i] != after[i])
                .collect();
            println!(
                "stored picture: slot bytes {}; {} other byte(s) changed{}",
                if after[at..at + 3] == rgb {
                    "CHANGED to the requested colour"
                } else {
                    "NOT changed"
                },
                others.len(),
                if others.is_empty() {
                    String::new()
                } else {
                    format!(" (first at byte {})", others[0])
                }
            );
            println!(
                "holding {secs} s: does key {slot} show {:02x}{:02x}{:02x} right now? (mode 13 must be active; --select does that)",
                rgb[0], rgb[1], rgb[2]
            );
            sleep(Duration::from_secs(secs));
            if no_restore {
                println!(
                    "left in place. Old colour of slot {slot}: {:02x}{:02x}{:02x}. Power cycle the keyboard now: does the key keep the new colour? Put it back with: key-set --slot {slot} --rgb {:02x}{:02x}{:02x}{}",
                    before[at], before[at + 1], before[at + 2], before[at], before[at + 1], before[at + 2],
                    if select { format!("   (and restore the LEDPARAM: {})", show(orig)) } else { String::new() }
                );
            } else {
                let old = [before[at], before[at + 1], before[at + 2]];
                k.send(&set_userpic_simple(layer, slot, old, algo))?;
                sleep(Duration::from_millis(300));
                let back = read_pic(&mut k)?;
                println!(
                    "restored slot {slot}: {:02x}{:02x}{:02x} ({})",
                    back[at],
                    back[at + 1],
                    back[at + 2],
                    if back[at..at + 3] == old {
                        "matches the old colour"
                    } else {
                        "DOES NOT match, restore with pic --restore"
                    }
                );
                if select {
                    restore_ledparam(&mut k, orig, algo)?;
                }
            }
        }
        Cmd::Ident { id } => {
            let req = get_request(CMD_GET_REV, &[], Pos::Bit7, algo);
            let rep = k.request(&req)?;
            println!("request {}", hex(&req[..16]));
            println!("reply   {}", hex(&rep));
            println!("valid   {}", valid_reply(&req, &rep, CMD_GET_REV));
            let hits = find_u16(&rep, id);
            if hits.is_empty() {
                println!("{id} ({id:#06x}) not found in the reply (LE or BE)");
            }
            for (o, e) in hits {
                println!("{id} ({id:#06x}) found at byte {o} ({e})");
            }
            println!(
                "bytes 1..3 as u16 LE (vendor firmware version): {}",
                u16::from_le_bytes([rep[1], rep[2]])
            );
        }
        Cmd::ReadLedparam => {
            for (name, pos) in [
                ("BIT7 checksum", Pos::Bit7),
                ("BIT8 checksum", Pos::Bit8),
                ("no checksum", Pos::None),
            ] {
                let req = get_request(CMD_GET_LEDPARAM, &[], pos, algo);
                let rep = k.request(&req)?;
                let ok = valid_reply(&req, &rep, CMD_GET_LEDPARAM);
                println!("{name}: request {}", hex(&req[..10]));
                println!("{name}: reply   {}", hex(&rep[..16]));
                match parse_ledparam(&rep) {
                    Some(l) if ok => println!("{name}: VALID  {}", show(l)),
                    _ => println!("{name}: not a valid reply"),
                }
            }
        }
        Cmd::ChecksumTest => {
            let (orig, _, pos) = read_ledparam(&mut k, Algo::OnesComplement)?;
            println!("original ({pos} read): {}", show(orig));
            // Static colour, byte sum < 128 so that the two algorithms differ. Different colours
            // so a stale state cannot look like acceptance.
            let tests = [
                (Algo::OnesComplement, [10u8, 5, 0]),
                (Algo::NextPowerOfTwo, [0u8, 5, 12]),
            ];
            let mut accepted = vec![];
            for (a, rgb) in tests {
                let p = LedParam {
                    mode: 1,
                    speed_raw: MAX_SPEED,
                    brightness: 1,
                    option: NORMAL,
                    rgb,
                };
                let pkt = set_ledparam(&p, a);
                let sum: u32 = pkt[..8].iter().map(|&b| b as u32).sum();
                println!(
                    "{a:?}: sum {sum}, checksum {:#04x}, packet {}",
                    pkt[8],
                    hex(&pkt[..10])
                );
                k.send(&pkt)?;
                sleep(Duration::from_millis(300));
                let now = read_ledparam(&mut k, Algo::OnesComplement)?.0;
                let ok = now.mode == p.mode && now.rgb == p.rgb;
                println!(
                    "{a:?}: readback {} -> {}",
                    show(now),
                    if ok { "ACCEPTED" } else { "rejected" }
                );
                if ok {
                    accepted.push(a);
                }
            }
            let verdict = match accepted.as_slice() {
                [Algo::OnesComplement] => "keyboard accepts OnesComplement only",
                [Algo::NextPowerOfTwo] => "keyboard accepts NextPowerOfTwo only",
                [_, _] => "keyboard accepted both (does not verify BIT8 checksum?)",
                _ => "keyboard accepted neither (or readback is not reliable)",
            };
            println!("RESULT: {verdict}");
            let back = accepted.first().copied().unwrap_or(Algo::OnesComplement);
            restore_ledparam(&mut k, orig, back)?;
        }
        Cmd::Direct { rgb, secs, cycle } => {
            let (orig, _, _) = read_ledparam(&mut k, algo)
                .context("cannot read the original state, not changing anything")?;
            println!("original: {}", show(orig));
            let res = (|| -> Result<()> {
                let p = LedParam {
                    mode: MODE_SCREEN_COLOR,
                    speed_raw: MAX_SPEED,
                    brightness: 4,
                    option: NORMAL,
                    rgb: [0; 3],
                };
                k.send(&set_ledparam(&p, algo))?;
                sleep(Duration::from_millis(500));
                let start = Instant::now();
                let mut n = 0u32;
                while start.elapsed() < Duration::from_secs(secs) {
                    let c = if cycle {
                        hue_rgb(start.elapsed().as_secs_f32() * 90.0)
                    } else {
                        rgb
                    };
                    k.send_gap(&set_direct(c, algo), DIRECT_GAP)?; // 40 ms: the one write faster than 100 ms
                    n += 1;
                }
                let el = start.elapsed().as_secs_f64();
                println!(
                    "sent {n} x 0x0E in {el:.2} s = {:.1} packets/s{}",
                    f64::from(n) / el,
                    if k.relay {
                        " (through the receiver relay, incl. acknowledgement polls)"
                    } else {
                        ""
                    }
                );
                Ok(())
            })();
            sleep(Duration::from_millis(200));
            restore_ledparam(&mut k, orig, algo)?;
            res?;
        }
        Cmd::Pic {
            slot,
            rgb,
            all,
            walk,
            from,
            to,
            backup,
            no_backup,
            restore,
        } => {
            if let Some(file) = restore {
                let text = std::fs::read_to_string(&file)?;
                let (orig, pic) = parse_backup(&text)?;
                println!(
                    "restoring {} picture bytes and LEDPARAM {}",
                    pic.len(),
                    show(orig)
                );
                write_pic(&mut k, &pic, algo)?;
                restore_ledparam(&mut k, orig, algo)?;
                return Ok(());
            }
            if slot.is_none() && !all && !walk {
                bail!("give --slot N, --all or --walk");
            }
            let (orig, _, _) =
                read_ledparam(&mut k, algo).context("cannot read the original LEDPARAM")?;
            if !no_backup {
                let mut text = format!("ledparam {}\n", hex(&set_ledparam(&orig, algo)[..8]));
                for page in 0..PIC_READ_PAGES {
                    let rep = k.request(&get_userpic_request(page as u8))?;
                    let _ = writeln!(text, "userpic {page} {}", hex(&rep));
                }
                std::fs::write(&backup, text)?;
                println!("saved current picture + LEDPARAM to {}", backup.display());
            }
            let sel = LedParam {
                mode: MODE_USERPIC,
                speed_raw: MAX_SPEED,
                brightness: 4,
                option: userpic_option(1),
                rgb: [0, 200, 200],
            };
            if walk {
                let keys = parse_csv_keys(PIC_CSV);
                for key in keys.iter().filter(|k| k.slot >= from && k.slot <= to) {
                    println!("slot {:3}  {}", key.slot, key.key);
                    write_pic(&mut k, &pic_buffer(&[key.slot], rgb), algo)?;
                    k.send(&set_ledparam(&sel, algo))?;
                    sleep(Duration::from_millis(1500));
                }
            } else {
                let lit: Vec<usize> = if all {
                    (0..PIC_SLOTS).collect()
                } else {
                    vec![slot.unwrap()]
                };
                write_pic(&mut k, &pic_buffer(&lit, rgb), algo)?;
                k.send(&set_ledparam(&sel, algo))?;
                println!(
                    "picture 1 written, mode 13 selected. Restore with: pic --restore {}",
                    backup.display()
                );
            }
        }
    }
    Ok(())
}

fn write_pic(k: &mut Kbd, data: &[u8], algo: Algo) -> Result<()> {
    for f in set_userpic_frames(data, algo) {
        k.send(&f)?;
    }
    sleep(Duration::from_millis(1000)); // vendor BIGCMDDELAY after the last frame
    Ok(())
}

/// Backup file: `ledparam <8 hex bytes>` and six `userpic <page> <64 hex bytes>` lines.
fn parse_backup(text: &str) -> Result<(LedParam, Vec<u8>)> {
    let mut orig = None;
    let mut pages: Vec<(usize, Vec<u8>)> = vec![];
    for line in text.lines() {
        let mut it = line.splitn(2, ' ');
        match (it.next(), it.next()) {
            (Some("ledparam"), Some(rest)) => {
                let b = from_hex(rest).map_err(anyhow::Error::msg)?;
                orig = Some(LedParam {
                    mode: b[1],
                    speed_raw: b[2],
                    brightness: b[3],
                    option: b[4],
                    rgb: [b[5], b[6], b[7]],
                });
            }
            (Some("userpic"), Some(rest)) => {
                let (p, h) = rest.split_once(' ').context("bad userpic line")?;
                pages.push((p.parse()?, from_hex(h).map_err(anyhow::Error::msg)?));
            }
            _ => {}
        }
    }
    pages.sort_by_key(|p| p.0);
    if pages.len() != PIC_READ_PAGES || pages.iter().any(|p| p.1.len() != 64) {
        bail!("backup must hold {PIC_READ_PAGES} userpic pages of 64 bytes");
    }
    // If the replies echo the command, they carry a header and the layout is unknown: refuse
    // rather than write a shifted picture to flash.
    if pages.iter().all(|p| p.1[0] == CMD_GET_USERPIC) {
        bail!("backup replies start with the 0x8C echo: header layout unverified, not restoring automatically");
    }
    let pic: Vec<u8> = pages.into_iter().flat_map(|p| p.1).collect();
    Ok((orig.context("no ledparam line")?, pic))
}
