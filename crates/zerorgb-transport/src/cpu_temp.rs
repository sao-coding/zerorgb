//! Pure decoding of the raw CPU thermal registers read through PawnIO.

/// AMD Zen `THM_TCON_CUR_TMP` (SMN `0x59800`): bits 31:21 are the temperature in 0.125 °C
/// steps; bit 19 selects the -49..206 °C range. Returns Tctl/Tdie in °C.
pub fn decode_amd_tctl(raw: u32) -> Option<f32> {
    let mut t = ((raw >> 21) & 0x7FF) as f32 * 0.125;
    if raw & (1 << 19) != 0 {
        t -= 49.0;
    }
    (-20.0..=150.0).contains(&t).then_some(t)
}

/// Intel `MSR_TEMPERATURE_TARGET` (`0x1A2`): bits 23:16 are TjMax in °C (0 reads as 100).
pub fn decode_intel_tjmax(raw: u64) -> u32 {
    match ((raw >> 16) & 0xFF) as u32 {
        0 => 100,
        v => v,
    }
}

/// Intel `IA32_PACKAGE_THERM_STATUS` (`0x1B1`): bit 31 marks the reading valid, bits 22:16 are
/// the distance below TjMax in °C.
pub fn decode_intel_package(tj_max: u32, raw: u64) -> Option<f32> {
    if raw & (1 << 31) == 0 {
        return None;
    }
    let below = ((raw >> 16) & 0x7F) as u32;
    let t = tj_max as f32 - below as f32;
    (-20.0..=150.0).contains(&t).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amd_decodes_plain_and_offset_range() {
        // 50.0 °C = 400 * 0.125, no range bit.
        assert_eq!(decode_amd_tctl(400 << 21), Some(50.0));
        // Range bit set: raw 0.125-steps value 784 = 98.0 -> 49.0 °C.
        assert_eq!(decode_amd_tctl((784 << 21) | (1 << 19)), Some(49.0));
        // Garbage (all ones) is rejected.
        assert_eq!(decode_amd_tctl(u32::MAX), None);
    }

    #[test]
    fn intel_decodes_tjmax_and_package() {
        assert_eq!(decode_intel_tjmax(0), 100);
        assert_eq!(decode_intel_tjmax(105 << 16), 105);
        assert_eq!(
            decode_intel_package(100, (1 << 31) | (30 << 16)),
            Some(70.0)
        );
        assert_eq!(decode_intel_package(100, 30 << 16), None);
    }
}
