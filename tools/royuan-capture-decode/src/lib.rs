//! Decoder for Royuan keyboard traffic in USBPcap captures (`.pcapng`).
//!
//! Only HID class SET_REPORT control transfers (`bmRequestType 0x21`, `bRequest 0x09`) to one
//! interface (default 2) of one USB vendor id (default 0x3151) are decoded. Nothing here talks to
//! a device. The protocol knowledge comes from OpenRGB (GPL-2.0-or-later), commit
//! 8e12f5b645977b1445a01595d0fe9942b04d8e0e, `RoyuanKeyboardController.cpp`.

use anyhow::{bail, Context, Result};
use pcap_parser::{Block, PcapBlockOwned, PcapError};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

/// `LINKTYPE_USBPCAP`
const LINKTYPE_USBPCAP: u16 = 249;
const TRANSFER_CONTROL: u8 = 2;
const STAGE_SETUP: u8 = 0;
const STAGE_DATA: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub bm_request_type: u8,
    pub b_request: u8,
    pub w_value: u16,
    pub w_index: u16,
    pub w_length: u16,
}

/// A control OUT transfer with its data stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    /// 1-based number of the pcapng packet that carried the setup stage.
    pub packet: u64,
    pub bus: u16,
    pub device: u16,
    pub setup: Setup,
    pub data: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Capture {
    pub transfers: Vec<Transfer>,
    /// (bus, device address) -> (vid, pid), learned from GET_DESCRIPTOR(device) responses.
    pub devices: HashMap<(u16, u16), (u16, u16)>,
    /// Setup stages whose data stage never showed up.
    pub incomplete: usize,
}

struct UsbPcapPacket<'a> {
    info: u8,
    bus: u16,
    device: u16,
    transfer: u8,
    stage: Option<u8>,
    data: &'a [u8],
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn parse_usbpcap(p: &[u8]) -> Option<UsbPcapPacket<'_>> {
    if p.len() < 27 {
        return None;
    }
    let header_len = usize::from(le16(p, 0));
    if header_len < 27 || header_len > p.len() {
        return None;
    }
    let transfer = p[22];
    let stage = (transfer == TRANSFER_CONTROL && header_len >= 28).then(|| p[27]);
    Some(UsbPcapPacket {
        info: p[16],
        bus: le16(p, 17),
        device: le16(p, 19),
        transfer,
        stage,
        data: &p[header_len..],
    })
}

fn parse_setup(d: &[u8]) -> Option<Setup> {
    (d.len() >= 8).then(|| Setup {
        bm_request_type: d[0],
        b_request: d[1],
        w_value: le16(d, 2),
        w_index: le16(d, 4),
        w_length: le16(d, 6),
    })
}

/// Read every control OUT transfer (and device descriptors) from USBPcap packets, in order.
pub fn read_capture(path: &Path) -> Result<Capture> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut reader = pcap_parser::create_reader(1 << 20, file)
        .map_err(|e| anyhow::anyhow!("{}: not a pcap/pcapng file: {e:?}", path.display()))?;
    let mut linktypes: Vec<u16> = Vec::new();
    let mut cap = Capture::default();
    let mut pending: HashMap<(u16, u16), (u64, Setup)> = HashMap::new();
    let mut packet_no = 0u64;
    let mut legacy_linktype: Option<u16> = None;
    loop {
        match reader.next() {
            Ok((offset, block)) => {
                let mut packet: Option<(u16, &[u8])> = None;
                match &block {
                    PcapBlockOwned::NG(Block::InterfaceDescription(idb)) => {
                        linktypes.push(idb.linktype.0 as u16);
                    }
                    PcapBlockOwned::NG(Block::EnhancedPacket(epb)) => {
                        let lt = linktypes.get(epb.if_id as usize).copied().unwrap_or(0);
                        let n = (epb.caplen as usize).min(epb.data.len());
                        packet = Some((lt, &epb.data[..n]));
                    }
                    PcapBlockOwned::NG(Block::SimplePacket(spb)) => {
                        let lt = linktypes.first().copied().unwrap_or(0);
                        packet = Some((lt, spb.data));
                    }
                    PcapBlockOwned::LegacyHeader(h) => legacy_linktype = Some(h.network.0 as u16),
                    PcapBlockOwned::Legacy(l) => {
                        packet = Some((legacy_linktype.unwrap_or(0), l.data));
                    }
                    _ => {}
                }
                if let Some((lt, data)) = packet {
                    packet_no += 1;
                    if lt == LINKTYPE_USBPCAP {
                        feed(&mut cap, &mut pending, packet_no, data);
                    }
                }
                reader.consume(offset);
            }
            Err(PcapError::Eof) => break,
            Err(PcapError::Incomplete(_)) => {
                reader
                    .refill()
                    .map_err(|e| anyhow::anyhow!("read error: {e:?}"))?;
            }
            Err(e) => bail!("{}: parse error: {e:?}", path.display()),
        }
    }
    cap.incomplete += pending.len();
    Ok(cap)
}

fn feed(
    cap: &mut Capture,
    pending: &mut HashMap<(u16, u16), (u64, Setup)>,
    packet_no: u64,
    raw: &[u8],
) {
    let Some(p) = parse_usbpcap(raw) else { return };
    if p.transfer != TRANSFER_CONTROL {
        return;
    }
    let key = (p.bus, p.device);
    let to_host = p.info & 1 == 1;
    // Device descriptor in a response: remember vid/pid of this bus/address.
    if to_host && p.data.len() >= 18 && p.data[0] == 0x12 && p.data[1] == 0x01 {
        cap.devices.insert(key, (le16(p.data, 8), le16(p.data, 10)));
        return;
    }
    if to_host {
        return;
    }
    match p.stage {
        Some(STAGE_SETUP) => {
            let Some(setup) = parse_setup(p.data) else {
                return;
            };
            if setup.bm_request_type & 0x80 != 0 {
                return; // device-to-host request
            }
            // A data stage that is part of the same packet (setup followed by the payload).
            if p.data.len() > 8 {
                let want = usize::from(setup.w_length);
                let end = if want == 0 {
                    p.data.len()
                } else {
                    (8 + want).min(p.data.len())
                };
                cap.transfers.push(Transfer {
                    packet: packet_no,
                    bus: p.bus,
                    device: p.device,
                    setup,
                    data: p.data[8..end].to_vec(),
                });
                pending.remove(&key);
            } else if setup.w_length == 0 {
                cap.transfers.push(Transfer {
                    packet: packet_no,
                    bus: p.bus,
                    device: p.device,
                    setup,
                    data: Vec::new(),
                });
            } else {
                if pending.insert(key, (packet_no, setup)).is_some() {
                    cap.incomplete += 1;
                }
            }
        }
        Some(STAGE_DATA) => {
            if let Some((packet, setup)) = pending.remove(&key) {
                cap.transfers.push(Transfer {
                    packet,
                    bus: p.bus,
                    device: p.device,
                    setup,
                    data: p.data.to_vec(),
                });
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algo {
    NextPowerOfTwo,
    OnesComplement,
}

impl Algo {
    pub const ALL: [Algo; 2] = [Algo::NextPowerOfTwo, Algo::OnesComplement];
    pub fn name(self) -> &'static str {
        match self {
            Algo::NextPowerOfTwo => "NextPowerOfTwo",
            Algo::OnesComplement => "OnesComplement",
        }
    }
}

/// OpenRGB `CalculateChecksum`.
pub fn checksum(algo: Algo, bytes: &[u8]) -> u8 {
    let sum: u32 = bytes.iter().map(|&b| u32::from(b)).sum();
    match algo {
        Algo::OnesComplement => 0xFF - (sum & 0xFF) as u8,
        Algo::NextPowerOfTwo => {
            let mut p = 1u32;
            while p < sum {
                p <<= 1;
            }
            (p.wrapping_sub(sum).wrapping_sub(1) & 0xFF) as u8
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub packet: u64,
    pub bus: u16,
    pub device: u16,
    pub vid_pid: Option<(u16, u16)>,
    /// 2 = output, 3 = feature
    pub report_type: u8,
    pub report_id: u8,
    /// Report bytes after the report id (the OpenRGB "byte 1..").
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn command(&self) -> Option<u8> {
        self.payload.first().copied()
    }
}

#[derive(Debug, Clone)]
pub struct Filter {
    pub vid: u16,
    pub interface: u16,
    /// Also keep devices whose descriptor is not in the capture.
    pub include_unknown_device: bool,
    /// Ignore the vendor id completely.
    pub any_vendor: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            vid: 0x3151,
            interface: 2,
            include_unknown_device: true,
            any_vendor: false,
        }
    }
}

pub fn frames(cap: &Capture, filter: &Filter) -> Vec<Frame> {
    let mut out = Vec::new();
    for t in &cap.transfers {
        let s = t.setup;
        // HID SET_REPORT: class request to an interface.
        if s.bm_request_type != 0x21 || s.b_request != 0x09 || s.w_index != filter.interface {
            continue;
        }
        let vid_pid = cap.devices.get(&(t.bus, t.device)).copied();
        match vid_pid {
            Some((vid, _)) if !filter.any_vendor && vid != filter.vid => continue,
            None if !filter.include_unknown_device && !filter.any_vendor => continue,
            _ => {}
        }
        let report_id = (s.w_value & 0xFF) as u8;
        let payload = if report_id != 0 && t.data.first() == Some(&report_id) {
            t.data[1..].to_vec()
        } else {
            t.data.clone()
        };
        out.push(Frame {
            packet: t.packet,
            bus: t.bus,
            device: t.device,
            vid_pid,
            report_type: (s.w_value >> 8) as u8,
            report_id,
            payload,
        });
    }
    out
}

/// Checksum candidates of one frame: (algo, position, valid). Positions 7 and 8 are the layouts
/// OpenRGB uses (7: GET / direct colour / userpic header, 8: SET_LED_PARAMS); `scan` also tries
/// every position up to 16 (coincidences are likely there).
pub fn checksum_report(payload: &[u8], scan: bool) -> Vec<(Algo, usize, bool)> {
    let mut out = Vec::new();
    let positions: Vec<usize> = if scan { (1..=16).collect() } else { vec![7, 8] };
    for pos in positions {
        if pos >= payload.len() {
            continue;
        }
        for algo in Algo::ALL {
            let ok = checksum(algo, &payload[..pos]) == payload[pos];
            if !scan || ok {
                out.push((algo, pos, ok));
            }
        }
    }
    out
}

fn hex(b: &[u8]) -> String {
    let mut s = String::new();
    for (i, x) in b.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// Hex with the trailing zero run collapsed.
fn hex_trimmed(b: &[u8]) -> String {
    let end = b.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
    let mut s = hex(&b[..end]);
    if end < b.len() {
        if end > 0 {
            s.push(' ');
        }
        let _ = write!(s, "(+{} x 00)", b.len() - end);
    }
    s
}

fn describe_checksums(payload: &[u8]) -> String {
    let known = checksum_report(payload, false);
    let valid: Vec<String> = known
        .iter()
        .filter(|(_, _, ok)| *ok)
        .map(|(a, p, _)| format!("{}@{p}", a.name()))
        .collect();
    if !valid.is_empty() {
        return format!("checksum OK: {}", valid.join(", "));
    }
    let scan: Vec<String> = checksum_report(payload, true)
        .iter()
        .map(|(a, p, _)| format!("{}@{p}", a.name()))
        .collect();
    if scan.is_empty() {
        "checksum: none of NextPowerOfTwo / OnesComplement matches at 7/8 or any of 1..16".into()
    } else {
        format!(
            "checksum: not at 7/8; matches elsewhere (maybe coincidence): {}",
            scan.join(", ")
        )
    }
}

/// A multi-frame transfer: consecutive frames of one command whose byte 3 counts 0, 1, 2, ...
/// (OpenRGB SET_USERPIC 0x0C: layer, 0xFF, frame index, length lo, length hi, 0, checksum, data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub command: u8,
    /// Indexes into the frame list.
    pub frames: Vec<usize>,
    /// Concatenation of the frames' bytes from offset 8.
    pub data: Vec<u8>,
}

pub fn group_frames(frames: &[Frame]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        let Some(cmd) = f.command() else { continue };
        if cmd != 0x0C || f.payload.len() < 8 {
            continue;
        }
        let idx = f.payload[3];
        let continues = idx != 0
            && groups.last().is_some_and(|g| {
                g.command == cmd
                    && frames[*g.frames.last().unwrap()].payload[3] + 1 == idx
                    && g.frames.last() == Some(&(i - 1))
            });
        if continues {
            let g = groups.last_mut().unwrap();
            g.frames.push(i);
            g.data.extend_from_slice(&f.payload[8..]);
        } else {
            groups.push(Group {
                command: cmd,
                frames: vec![i],
                data: f.payload[8..].to_vec(),
            });
        }
    }
    groups
}

pub fn render_decode(frames: &[Frame]) -> String {
    let mut out = String::new();
    let groups = group_frames(frames);
    let mut group_at: HashMap<usize, &Group> = HashMap::new();
    for g in &groups {
        group_at.insert(g.frames[0], g);
    }
    for (n, f) in frames.iter().enumerate() {
        let ids = f.vid_pid.map_or("vid:pid unknown".to_string(), |(v, p)| {
            format!("{v:04x}:{p:04x}")
        });
        let kind = match f.report_type {
            3 => "FEATURE",
            2 => "OUTPUT",
            _ => "REPORT?",
        };
        let _ = writeln!(
            out,
            "#{n} pkt {} dev {}.{} [{ids}] {kind} id={} len={}",
            f.packet,
            f.bus,
            f.device,
            f.report_id,
            f.payload.len()
        );
        match f.command() {
            None => {
                let _ = writeln!(out, "    (empty payload)");
            }
            Some(cmd) => {
                let hdr_end = f.payload.len().min(8);
                let _ = writeln!(
                    out,
                    "    cmd 0x{cmd:02x}  header(1..8) {}",
                    hex(&f.payload[1..hdr_end])
                );
                let _ = writeln!(out, "    {}", describe_checksums(&f.payload));
                let _ = writeln!(out, "    payload {}", hex_trimmed(&f.payload));
            }
        }
        if let Some(g) = group_at.get(&n) {
            if g.frames.len() > 1 || g.command == 0x0C {
                let last = *g.frames.last().unwrap();
                let _ = writeln!(
                    out,
                    "    GROUP cmd 0x{:02x}: frames #{n}..#{last} ({} frames), reassembled data (bytes 8.. of each frame) = {} bytes",
                    g.command,
                    g.frames.len(),
                    g.data.len()
                );
                let triples = nonzero_triples(&g.data);
                if !triples.is_empty() {
                    let _ = writeln!(
                        out,
                        "    non-zero RGB triples (HYPOTHESIS slot = offset/3): {triples}"
                    );
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "{} frame(s), {} multi-frame group(s)",
        frames.len(),
        groups.len()
    );
    out
}

/// Non-zero 3-byte groups, runs of identical colours collapsed ("slots 0..=63: 111111").
fn nonzero_triples(data: &[u8]) -> String {
    let mut runs: Vec<(usize, usize, String)> = Vec::new();
    for (i, c) in data.chunks(3).enumerate() {
        if c.iter().all(|&b| b == 0) {
            continue;
        }
        let h = hex(c).replace(' ', "");
        match runs.last_mut() {
            Some((_, last, prev)) if *last + 1 == i && *prev == h => *last = i,
            _ => runs.push((i, i, h)),
        }
    }
    runs.iter()
        .map(|(a, b, h)| {
            if a == b {
                format!("slot {a}: {h}")
            } else {
                format!("slots {a}..={b}: {h}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------------------
// Diff
// ---------------------------------------------------------------------------------------

pub fn diff_bytes(a: &[u8], b: &[u8]) -> Vec<(usize, Option<u8>, Option<u8>)> {
    let mut v = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied();
        let y = b.get(i).copied();
        if x != y {
            v.push((i, x, y));
        }
    }
    v
}

fn fmt_byte(b: Option<u8>) -> String {
    b.map_or("--".into(), |b| format!("{b:02x}"))
}

/// Compare two decoded captures frame by frame (in order) and group by group.
pub fn render_diff(a: &[Frame], b: &[Frame]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "A: {} frame(s), B: {} frame(s)", a.len(), b.len());
    let mut any = false;
    for i in 0..a.len().max(b.len()) {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => {
                if x.payload.first() != y.payload.first() {
                    any = true;
                    let _ = writeln!(
                        out,
                        "#{i}: command differs: A 0x{} vs B 0x{}",
                        fmt_byte(x.command()),
                        fmt_byte(y.command())
                    );
                    continue;
                }
                let d = diff_bytes(&x.payload, &y.payload);
                if !d.is_empty() {
                    any = true;
                    let cmd = x.command().unwrap_or(0);
                    let _ = writeln!(out, "#{i} cmd 0x{cmd:02x}: {} byte(s) differ", d.len());
                    for (off, p, q) in d {
                        let _ = writeln!(
                            out,
                            "    payload offset {off} (0x{off:02x}): {} -> {}",
                            fmt_byte(p),
                            fmt_byte(q)
                        );
                    }
                }
            }
            (Some(x), None) => {
                any = true;
                let _ = writeln!(out, "#{i}: only in A (cmd 0x{})", fmt_byte(x.command()));
            }
            (None, Some(y)) => {
                any = true;
                let _ = writeln!(out, "#{i}: only in B (cmd 0x{})", fmt_byte(y.command()));
            }
            (None, None) => {}
        }
    }
    let (ga, gb) = (group_frames(a), group_frames(b));
    for (gi, (x, y)) in ga.iter().zip(gb.iter()).enumerate() {
        let d = diff_bytes(&x.data, &y.data);
        if d.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "group {gi} (cmd 0x{:02x}), reassembled data: {} byte(s) differ",
            x.command,
            d.len()
        );
        for (off, p, q) in d {
            let _ = writeln!(
                out,
                "    data offset {off} (0x{off:02x}; HYPOTHESIS slot {} channel {}): {} -> {}",
                off / 3,
                off % 3,
                fmt_byte(p),
                fmt_byte(q)
            );
        }
    }
    if ga.len() != gb.len() {
        let _ = writeln!(out, "note: A has {} group(s), B has {}", ga.len(), gb.len());
    }
    if !any && ga.len() == gb.len() {
        let _ = writeln!(out, "no payload differences");
    }
    out
}

#[cfg(test)]
mod tests;
