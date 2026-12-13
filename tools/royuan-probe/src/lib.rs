//! Packet builders and checksums for the Royuan "PK02" (yc500 family) feature-report protocol.
//! Pure functions, no device access. Facts come from observing the vendor app's traffic and the
//! OpenRGB legacy profile; see `docs/hardware/royuan-keyboard.md` for what is verified.
//!
//! Every packet here is the 64 data bytes of a feature report (report id 0 is added on send).

pub const VID: u16 = 0x3151;
pub const PIDS: [u16; 2] = [0x4010, 0x4011];
pub const INTERFACE: i32 = 2;

pub const CMD_SET_LEDPARAM: u8 = 0x07;
pub const CMD_SET_AUDIO: u8 = 0x0D; // never sent, listed for the blocklist
pub const CMD_SET_DIRECT: u8 = 0x0E; // "SET_WINDOS" / screen colour
pub const CMD_SET_USERPIC: u8 = 0x0C;
pub const CMD_GET_REV: u8 = 0x80;
pub const CMD_GET_LEDPARAM: u8 = 0x87;
pub const CMD_GET_USERPIC: u8 = 0x8C;
/// SET_USERPIC_SIMPLE: one key of a picture (layer, slot, RGB). Unverified; only `key-set` sends it.
pub const CMD_SET_USERPIC_SIMPLE: u8 = 0x14;

/// Commands this tool must never send (bootloader / OLED boot, receiver RF bootloader).
pub const FORBIDDEN: [u8; 4] = [0x7F, 0x30, 0x31, 0xF8];

// ---- 2.4 GHz receiver (3151:4011) relay -----------------------------------------------------
// Facts from the sharkfin PROTOCOL.md (hardware-verified there, not by us) and the vendor app:
// receiver opcodes use the BIT7 ones-complement checksum; a keyboard packet is only passed on
// after `[0xF6, 10]`; GET replies are released with a bare 0xFC. 0xF0 / 0xF1 are unsupported on
// 0x4011 and 0xF8 is the RF bootloader: never sent.
pub const CMD_RF_TARGET: u8 = 0xF6;
pub const CMD_RF_STATUS: u8 = 0xF7;
pub const CMD_RF_LINK: u8 = 0xFB;
pub const CMD_RF_RELEASE: u8 = 0xFC;
pub const RF_TARGET_KEYBOARD: u8 = 10;
/// Status polls per wait and the gap between two polls.
pub const RF_POLLS: usize = 5;
pub const RF_POLL_MS: u64 = 100;
/// The receiver accepts the next packet this long after a relayed SET.
pub const RF_GAP_MS: u64 = 70;

/// Receiver product ids built in (the plugin manifest's dongle rules are added on top).
pub const DONGLE_PIDS: [u16; 1] = [0x4011];

/// Receiver opcode packet (BIT7 ones-complement checksum).
pub fn rf_packet(cmd: u8, arg: Option<u8>) -> Packet {
    let mut b = [0u8; 64];
    b[0] = cmd;
    if let Some(a) = arg {
        b[1] = a;
    }
    seal(&mut b, Pos::Bit7, Algo::OnesComplement);
    b
}

/// Decoded 0xF7 reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RfStatus {
    /// byte 0: a relayed reply is waiting
    pub waiting: bool,
    /// byte 1
    pub battery: u8,
    /// byte 3, raw (the doc says 0 = keyboard online; unverified)
    pub flag: u8,
    /// byte 5: the receiver accepts a command to relay
    pub ready: bool,
    /// byte 6: 1 keyboard / 2 mouse / 3 both
    pub targets: u8,
}

pub fn parse_rf_status(r: &Packet) -> RfStatus {
    RfStatus {
        waiting: r[0] == 1,
        battery: r[1],
        flag: r[3],
        ready: r[5] == 1,
        targets: r[6],
    }
}

/// Decoded 0xFB reply: `00 64 00 01 00` offline, `00 64 01 01 00` online (None = other pattern).
pub fn parse_rf_link(r: &Packet) -> Option<bool> {
    match r[..5] {
        [0, 100, 0, 1, 0] => Some(false),
        [0, 100, 1, 1, 0] => Some(true),
        _ => None,
    }
}

/// Product ids of the `[[match]]` rules marked as a dongle in plugin.toml (a rule line
/// containing "dongle" in its comment, e.g. `[[match]] # 2.4 GHz dongle`).
pub fn dongle_pids_from_manifest(toml: &str) -> Vec<u16> {
    let mut out = vec![];
    let mut in_dongle = false;
    for line in toml.lines() {
        let t = line.trim();
        if t.starts_with("[[") {
            in_dongle = t.starts_with("[[match]]") && t.to_ascii_lowercase().contains("dongle");
        } else if in_dongle && t.starts_with("pid") {
            if let Some(v) = t.split('=').nth(1) {
                let v = v.split('#').next().unwrap_or("").trim();
                let parsed = match v.strip_prefix("0x") {
                    Some(h) => u16::from_str_radix(h, 16),
                    None => v.parse(),
                };
                if let Ok(p) = parsed {
                    out.push(p);
                }
            }
            in_dongle = false;
        }
    }
    out
}

pub const MODE_USERPIC: u8 = 13;
pub const MODE_SCREEN_COLOR: u8 = 21;
pub const MAX_SPEED: u8 = 4;
pub const NORMAL: u8 = 7;
/// SET_LEDPARAM option byte for picture slot 1..=5 in mode 13.
pub fn userpic_option(picture: u8) -> u8 {
    (picture.clamp(1, 5) - 1) << 4
}

pub const PIC_SLOTS: usize = 128;
pub const PIC_BYTES: usize = PIC_SLOTS * 3; // 384
pub const PIC_FRAMES: usize = 7;
pub const PIC_FRAME_DATA: usize = 56;
pub const PIC_READ_PAGES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algo {
    /// `0xFF - (sum & 0xFF)`
    OnesComplement,
    /// OpenRGB legacy: smallest power of two p >= sum (from 1); `(p - sum - 1) & 0xFF`.
    NextPowerOfTwo,
}

impl Algo {
    pub fn compute(self, bytes: &[u8]) -> u8 {
        let sum: u32 = bytes.iter().map(|&b| b as u32).sum();
        match self {
            Algo::OnesComplement => 0xFF - (sum & 0xFF) as u8,
            Algo::NextPowerOfTwo => {
                let mut p: u32 = 1;
                while p < sum {
                    p <<= 1;
                }
                (p.wrapping_sub(sum).wrapping_sub(1) & 0xFF) as u8
            }
        }
    }
}

/// Where the iot_driver-style checksum goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pos {
    /// byte 7 over bytes 0..7
    Bit7,
    /// byte 8 over bytes 0..8
    Bit8,
    None,
}

pub type Packet = [u8; 64];

pub fn seal(p: &mut Packet, pos: Pos, algo: Algo) {
    match pos {
        Pos::Bit7 => p[7] = algo.compute(&p[..7]),
        Pos::Bit8 => p[8] = algo.compute(&p[..8]),
        Pos::None => {}
    }
}

/// Raw SET_LEDPARAM fields. `speed_raw` is the byte as sent (the vendor sends `4 - speed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LedParam {
    pub mode: u8,
    pub speed_raw: u8,
    pub brightness: u8,
    pub option: u8,
    pub rgb: [u8; 3],
}

pub fn set_ledparam(p: &LedParam, algo: Algo) -> Packet {
    let mut b = [0u8; 64];
    b[0] = CMD_SET_LEDPARAM;
    b[1] = p.mode;
    b[2] = p.speed_raw;
    b[3] = p.brightness;
    b[4] = p.option;
    b[5..8].copy_from_slice(&p.rgb);
    seal(&mut b, Pos::Bit8, algo);
    b
}

/// Parse a 0x87 reply (64 bytes, report id already stripped). `None` when byte 0 is not 0x87.
pub fn parse_ledparam(reply: &[u8]) -> Option<LedParam> {
    if reply.len() < 8 || reply[0] != CMD_GET_LEDPARAM {
        return None;
    }
    Some(LedParam {
        mode: reply[1],
        speed_raw: reply[2],
        brightness: reply[3],
        option: reply[4],
        rgb: [reply[5], reply[6], reply[7]],
    })
}

/// GET request: `[cmd, ...]`, optionally sealed.
pub fn get_request(cmd: u8, args: &[u8], pos: Pos, algo: Algo) -> Packet {
    let mut b = [0u8; 64];
    b[0] = cmd;
    b[1..1 + args.len()].copy_from_slice(args);
    seal(&mut b, pos, algo);
    b
}

/// SET_DIRECT (0x0E): R, G, B at bytes 1..4, BIT7 checksum.
pub fn set_direct(rgb: [u8; 3], algo: Algo) -> Packet {
    let mut b = [0u8; 64];
    b[0] = CMD_SET_DIRECT;
    b[1..4].copy_from_slice(&rgb);
    seal(&mut b, Pos::Bit7, algo);
    b
}

/// Pad / cut a picture to 7 * 56 bytes.
pub fn pad_pic(data: &[u8]) -> Vec<u8> {
    let mut v = data.to_vec();
    v.resize(PIC_FRAMES * PIC_FRAME_DATA, 0);
    v
}

/// The 7 SET_USERPIC frames for a picture buffer (3 bytes RGB per slot, 384 bytes).
pub fn set_userpic_frames(data: &[u8], algo: Algo) -> Vec<Packet> {
    let data = pad_pic(data);
    let total = (64 * PIC_READ_PAGES) as u16;
    (0..PIC_FRAMES)
        .map(|f| {
            let mut b = [0u8; 64];
            b[0] = CMD_SET_USERPIC;
            b[1] = 0; // layer
            b[2..4].copy_from_slice(&total.to_le_bytes());
            b[4] = f as u8;
            seal(&mut b, Pos::Bit7, algo);
            b[8..64].copy_from_slice(&data[f * PIC_FRAME_DATA..(f + 1) * PIC_FRAME_DATA]);
            b
        })
        .collect()
}

/// SET_USERPIC_SIMPLE (0x14): `[0x14, layer, slot, 0, 0, 0, 0, checksum, r, g, b]`, BIT7 checksum
/// over bytes 0..6. The layout is from the vendor protocol notes (docs/hardware/royuan-keyboard.md);
/// whether it changes one key at once and whether it is stored is what `key-set` finds out.
pub fn set_userpic_simple(layer: u8, slot: u8, rgb: [u8; 3], algo: Algo) -> Packet {
    let mut b = [0u8; 64];
    b[0] = CMD_SET_USERPIC_SIMPLE;
    b[1] = layer;
    b[2] = slot;
    seal(&mut b, Pos::Bit7, algo);
    b[8..11].copy_from_slice(&rgb);
    b
}

/// GET_USERPIC request for read page 0..6: `[0x8C, layer 0, page]` with the BIT7 ones-complement checksum (verified: reads only answer with it).
pub fn get_userpic_request(page: u8) -> Packet {
    get_request(CMD_GET_USERPIC, &[0, page], Pos::Bit7, Algo::OnesComplement)
}

/// Picture buffer with only `lit` slots coloured.
pub fn pic_buffer(lit: &[usize], rgb: [u8; 3]) -> Vec<u8> {
    let mut v = vec![0u8; PIC_BYTES];
    for &s in lit {
        if s < PIC_SLOTS {
            v[s * 3..s * 3 + 3].copy_from_slice(&rgb);
        }
    }
    v
}

/// Offsets where `value` appears in `data` as little-endian / big-endian u16.
pub fn find_u16(data: &[u8], value: u16) -> Vec<(usize, &'static str)> {
    let le = value.to_le_bytes();
    let be = value.to_be_bytes();
    let mut out = vec![];
    for i in 0..data.len().saturating_sub(1) {
        if data[i..i + 2] == le {
            out.push((i, "LE"));
        }
        if data[i..i + 2] == be {
            out.push((i, "BE"));
        }
    }
    out
}

/// Hue 0..360 at full saturation/value.
pub fn hue_rgb(h: f32) -> [u8; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

pub fn parse_rgb(s: &str) -> Result<[u8; 3], String> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return Err("expected RRGGBB".into());
    }
    let v = u32::from_str_radix(s, 16).map_err(|e| e.to_string())?;
    Ok([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

pub fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn from_hex(s: &str) -> Result<Vec<u8>, String> {
    s.split_whitespace()
        .map(|t| u8::from_str_radix(t, 16).map_err(|e| format!("{t}: {e}")))
        .collect()
}

/// One row of `layouts/pk02.csv`.
#[derive(Clone, Debug)]
pub struct CsvKey {
    pub slot: usize,
    pub key: String,
}

/// Minimal parser for the layout CSV (quoted fields, `""` escapes not needed).
pub fn parse_csv_keys(csv: &str) -> Vec<CsvKey> {
    let mut out = vec![];
    for line in csv.lines().skip(1) {
        let mut fields = vec![];
        let mut cur = String::new();
        let mut q = false;
        for c in line.chars() {
            match c {
                '"' => q = !q,
                ',' if !q => fields.push(std::mem::take(&mut cur)),
                _ => cur.push(c),
            }
        }
        fields.push(cur);
        if fields.len() >= 4 {
            if let Ok(slot) = fields[0].parse() {
                out.push(CsvKey {
                    slot,
                    key: fields[3].clone(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_algos_agree_for_257_to_512() {
        let b = [0x07, 0x01, 0x00, 0x04, 0x07, 0xff, 0x80, 0x00]; // sum 402
        assert_eq!(Algo::NextPowerOfTwo.compute(&b), 0x6d);
        assert_eq!(Algo::OnesComplement.compute(&b), 0x6d);
    }

    #[test]
    fn checksum_algos_differ_below_128() {
        let b = [0x07, 0x01, 0x04, 0x01, 0x07, 10, 5, 0]; // sum 35
        assert_eq!(Algo::OnesComplement.compute(&b), 0xFF - 35);
        assert_eq!(Algo::NextPowerOfTwo.compute(&b), 64 - 35 - 1);
        assert_ne!(
            Algo::OnesComplement.compute(&b),
            Algo::NextPowerOfTwo.compute(&b)
        );
    }

    #[test]
    fn checksum_edge_cases() {
        let b = [0x07, 0x01, 0x00, 0x04, 0x07, 100, 0, 0]; // sum 119 -> differ
        assert_ne!(
            Algo::OnesComplement.compute(&b),
            Algo::NextPowerOfTwo.compute(&b)
        );
        let b = [0x07, 0x01, 0x00, 0x04, 0x07, 200, 0, 0]; // sum 219
        assert_eq!(
            Algo::OnesComplement.compute(&b),
            Algo::NextPowerOfTwo.compute(&b)
        );
        // exact power of two: p == sum -> p - sum - 1 wraps to 0xFF
        assert_eq!(Algo::NextPowerOfTwo.compute(&[128]), 0xFF);
        assert_eq!(Algo::NextPowerOfTwo.compute(&[0]), 0x00);
    }

    #[test]
    fn ledparam_layout_and_checksum() {
        let p = set_ledparam(
            &LedParam {
                mode: 21,
                speed_raw: 4,
                brightness: 4,
                option: 7,
                rgb: [1, 2, 3],
            },
            Algo::OnesComplement,
        );
        assert_eq!(&p[..8], &[0x07, 21, 4, 4, 7, 1, 2, 3]);
        assert_eq!(p[8], 0xFF - ((7 + 21 + 4 + 4 + 7 + 1 + 2 + 3) & 0xFF) as u8);
        assert!(p[9..].iter().all(|&x| x == 0));
    }

    #[test]
    fn ledparam_roundtrip() {
        let mut reply = [0u8; 64];
        reply[..8].copy_from_slice(&[0x87, 13, 4, 4, 0, 0, 200, 200]);
        let l = parse_ledparam(&reply).unwrap();
        assert_eq!(l.mode, 13);
        assert_eq!(l.rgb, [0, 200, 200]);
        reply[0] = 0;
        assert!(parse_ledparam(&reply).is_none());
    }

    #[test]
    fn userpic_frames() {
        let data = pic_buffer(&[0, 127], [1, 2, 3]);
        let f = set_userpic_frames(&data, Algo::OnesComplement);
        assert_eq!(f.len(), 7);
        for (i, p) in f.iter().enumerate() {
            assert_eq!(p[0], 0x0C);
            assert_eq!(p[1], 0);
            assert_eq!(&p[2..4], &[0x80, 0x01]);
            assert_eq!(p[4] as usize, i);
            assert_eq!(&p[5..7], &[0, 0]);
            assert_eq!(p[7], Algo::OnesComplement.compute(&p[..7]));
        }
        assert_eq!(&f[0][8..11], &[1, 2, 3]);
        // slot 127 = bytes 381..384 -> frame 6, offset 381 - 336 = 45
        assert_eq!(&f[6][8 + 45..8 + 48], &[1, 2, 3]);
        assert!(f[6][8 + 48..].iter().all(|&x| x == 0)); // zero padding to 392
    }

    #[test]
    fn userpic_options() {
        assert_eq!(userpic_option(1), 0x00);
        assert_eq!(userpic_option(2), 0x10);
        assert_eq!(userpic_option(5), 0x40);
    }

    #[test]
    fn direct_packet() {
        let p = set_direct([255, 0, 128], Algo::OnesComplement);
        assert_eq!(&p[..4], &[0x0E, 255, 0, 128]);
        assert_eq!(p[7], 0xFF - ((0x0E + 255 + 128) & 0xFF) as u8);
    }

    #[test]
    fn simple_userpic_packet() {
        let p = set_userpic_simple(0, 5, [1, 2, 3], Algo::OnesComplement);
        assert_eq!(&p[..3], &[0x14, 0, 5]);
        assert_eq!(p[7], 0xFF - (0x14 + 5));
        assert_eq!(&p[8..11], &[1, 2, 3]);
        assert!(p[11..].iter().all(|&b| b == 0));
    }

    #[test]
    fn get_requests() {
        // Verified on a PK02: GET requests need the BIT7 checksum at byte 7.
        let p = get_userpic_request(3);
        assert_eq!(&p[..3], &[0x8C, 0, 3]);
        assert_eq!(p[7], 0xFF - (0x8C + 3));
        let p = get_request(CMD_GET_LEDPARAM, &[], Pos::Bit7, Algo::OnesComplement);
        assert_eq!((p[0], p[7], p[8]), (0x87, 0x78, 0));
        let p = get_request(CMD_GET_REV, &[], Pos::Bit7, Algo::OnesComplement);
        assert_eq!((p[0], p[7]), (0x80, 0x7f));
    }

    #[test]
    fn receiver_packets() {
        let p = rf_packet(CMD_RF_STATUS, None);
        assert_eq!((p[0], p[7]), (0xF7, 0x08));
        let p = rf_packet(CMD_RF_TARGET, Some(RF_TARGET_KEYBOARD));
        assert_eq!(&p[..2], &[0xF6, 10]);
        assert_eq!(p[7], 0xFF - ((0xF6 + 10) & 0xFF) as u8);
        let p = rf_packet(CMD_RF_RELEASE, None);
        assert_eq!((p[0], p[7]), (0xFC, 0x03));
        assert!(FORBIDDEN.contains(&0xF8));
    }

    #[test]
    fn receiver_status_and_link_decode() {
        let mut r = [0u8; 64];
        r[..7].copy_from_slice(&[1, 87, 0, 0, 0, 1, 1]);
        let s = parse_rf_status(&r);
        assert!(s.waiting && s.ready);
        assert_eq!((s.battery, s.flag, s.targets), (87, 0, 1));
        assert!(!parse_rf_status(&[0u8; 64]).ready);
        let mut l = [0u8; 64];
        l[..5].copy_from_slice(&[0, 100, 1, 1, 0]);
        assert_eq!(parse_rf_link(&l), Some(true));
        l[2] = 0;
        assert_eq!(parse_rf_link(&l), Some(false));
        l[4] = 9;
        assert_eq!(parse_rf_link(&l), None);
    }

    #[test]
    fn dongle_pids_come_from_the_manifest() {
        let toml = include_str!("../../../plugins/royuan-keyboard/plugin.toml");
        assert_eq!(dongle_pids_from_manifest(toml), vec![0x4011]);
        assert!(DONGLE_PIDS.contains(&0x4011));
    }

    #[test]
    fn find_ident() {
        let mut r = [0u8; 64];
        r[5] = 0x0A;
        r[6] = 0x04;
        assert_eq!(find_u16(&r, 0x040A), vec![(5, "LE")]);
        assert!(FORBIDDEN
            .iter()
            .all(|c| ![CMD_SET_LEDPARAM, CMD_SET_DIRECT, CMD_SET_USERPIC].contains(c)));
    }

    #[test]
    fn csv_and_rgb() {
        let k = parse_csv_keys(include_str!(
            "../../../plugins/royuan-keyboard/layouts/pk02.csv"
        ));
        assert_eq!(k.len(), 102);
        assert_eq!(k.iter().find(|k| k.slot == 59).unwrap().key, "FN");
        assert_eq!(parse_rgb("ff8000").unwrap(), [255, 128, 0]);
        assert!(parse_rgb("ff80").is_err());
        assert_eq!(hue_rgb(0.0), [255, 0, 0]);
        assert_eq!(hue_rgb(120.0), [0, 255, 0]);
    }
}
