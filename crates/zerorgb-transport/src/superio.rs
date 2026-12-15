//! Super-IO chip identification for motherboard fan readings (pure, no hardware access).
//!
//! Only Nuvoton chips from the NCT6779D onward are recognised: they all report fan speed
//! directly in RPM at bank 4, registers 0x4C0.. (Linux `nct6775`, `NCT6779_REG_FAN`).

/// Register (bank << 8 | index) of each fan's 16-bit RPM value, high byte first.
pub const NCT_FAN_RPM_REGS: [u16; 7] = [0x4C0, 0x4C2, 0x4C4, 0x4C6, 0x4C8, 0x4CA, 0x4CE];

/// A recognised Super-IO chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NuvotonChip {
    pub name: &'static str,
    /// Fan tachometer inputs the chip has.
    pub fans: usize,
}

/// Identify a Nuvoton chip from configuration registers 0x20 (high) and 0x21 (low).
/// The low three bits are the revision, as in Linux `nct6775` (`SIO_ID_MASK = 0xFFF8`).
pub fn identify_nuvoton(id: u16) -> Option<NuvotonChip> {
    let (name, fans) = match id & 0xFFF8 {
        0xC560 => ("NCT6779D", 5),
        0xC800 => ("NCT6791D", 6),
        0xC910 => ("NCT6792D", 6),
        0xD120 => ("NCT6793D", 6),
        0xD350 => ("NCT6795D", 6),
        0xD420 => ("NCT6796D", 7),
        0xD450 => ("NCT6797D", 7),
        0xD428 => ("NCT6798D", 7),
        0xD800 => ("NCT6799D", 7),
        _ => return None,
    };
    Some(NuvotonChip { name, fans })
}

/// Decode a fan RPM register pair. 0 means stopped or not connected; 0xFFFF is no reading.
pub fn decode_rpm(high: u8, low: u8) -> Option<u32> {
    match u16::from_be_bytes([high, low]) {
        0xFFFF => None,
        v => Some(u32::from(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_nct6798d_with_revision_bits() {
        // Seen on an ASUS TUF GAMING B560-PLUS WIFI.
        assert_eq!(identify_nuvoton(0xD42B).unwrap().name, "NCT6798D");
        assert_eq!(identify_nuvoton(0xD428).unwrap().fans, 7);
    }

    #[test]
    fn keeps_nct6796d_and_nct6798d_apart() {
        assert_eq!(identify_nuvoton(0xD423).unwrap().name, "NCT6796D");
        assert_eq!(identify_nuvoton(0xD42F).unwrap().name, "NCT6798D");
    }

    #[test]
    fn rejects_empty_bus_and_unknown_chips() {
        assert_eq!(identify_nuvoton(0xFFFF), None);
        assert_eq!(identify_nuvoton(0x0000), None);
        assert_eq!(identify_nuvoton(0x9090), None);
        assert_eq!(identify_nuvoton(0x8688), None); // ITE IT8688E
    }

    #[test]
    fn decodes_rpm() {
        assert_eq!(decode_rpm(0x04, 0x70), Some(1136));
        assert_eq!(decode_rpm(0, 0), Some(0));
        assert_eq!(decode_rpm(0xFF, 0xFF), None);
    }
}
