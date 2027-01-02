//! Nuvoton NCT6779D to NCT6799D (most ASUS boards, many others).
//!
//! They all report fan speed directly in RPM at bank 4, registers 0x4C0.. (Linux `nct6775`,
//! `NCT6779_REG_FAN`), and share the same fan output registers (`NCT6775_REG_PWM`,
//! `NCT6775_REG_FAN_MODE`).

use zerorgb_core::Result;

use super::{bad_state, mismatch, no_output, FanChip, FanOutput, PortIo};

/// Register (bank << 8 | index) of each fan's 16-bit RPM value, high byte first.
const RPM: [u16; 7] = [0x4C0, 0x4C2, 0x4C4, 0x4C6, 0x4C8, 0x4CA, 0x4CE];
/// Duty each output is running at, whoever controls it.
const RUNNING: [u16; 7] = [0x001, 0x003, 0x011, 0x013, 0x015, 0xA09, 0xB09];
/// Duty to run at while the output is in manual mode.
const DUTY: [u16; 7] = [0x109, 0x209, 0x309, 0x809, 0x909, 0xA09, 0xB09];
/// Bits 7:4 select how the output is controlled (0 = manual, 4 = SmartFan IV...); the low bits
/// belong to the BIOS curve and must be kept.
const MODE: [u16; 7] = [0x102, 0x202, 0x302, 0x802, 0x902, 0xA02, 0xB02];
const MODE_MANUAL: u8 = 0;
const BANK_SELECT: u8 = 0x4E;

/// Identify a chip from configuration registers 0x20 (high) and 0x21 (low): name and number of
/// fans. The low three bits are the revision, as in Linux `nct6775` (`SIO_ID_MASK = 0xFFF8`).
pub fn identify(id: u16) -> Option<(&'static str, usize)> {
    Some(match id & 0xFFF8 {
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
    })
}

/// Chips from the NCT6791D on can have access to the hardware monitor locked.
pub fn has_io_space_lock(id: u16) -> bool {
    identify(id).is_some_and(|(name, _)| name != "NCT6779D")
}

pub struct Nct677x {
    name: &'static str,
    fans: usize,
    base: u16,
}

/// Banked register access; puts the bank back for whoever uses the chip next (BIOS, monitors).
struct Regs<'a> {
    io: &'a dyn PortIo,
    addr: u16,
    data: u16,
}

impl Regs<'_> {
    fn select(&self, reg: u16) -> Result<()> {
        self.io.outb(self.addr, BANK_SELECT)?;
        self.io.outb(self.data, (reg >> 8) as u8)?;
        self.io.outb(self.addr, reg as u8)
    }
    fn read(&self, reg: u16) -> Result<u8> {
        self.select(reg)?;
        self.io.inb(self.data)
    }
    fn write(&self, reg: u16, value: u8) -> Result<()> {
        self.select(reg)?;
        self.io.outb(self.data, value)
    }
}

/// The mode register with its mode bits replaced.
fn with_mode(reg: u8, mode: u8) -> u8 {
    (reg & 0x0F) | (mode << 4)
}

/// 0 means stopped or not connected; 0xFFFF is no reading.
fn decode_rpm(high: u8, low: u8) -> Option<u32> {
    match u16::from_be_bytes([high, low]) {
        0xFFFF => None,
        v => Some(u32::from(v)),
    }
}

impl Nct677x {
    /// `base` is the hardware monitor's base port.
    pub fn new(id: u16, base: u16) -> Option<Self> {
        let (name, fans) = identify(id)?;
        Some(Self { name, fans, base })
    }

    fn with_regs<T>(&self, io: &dyn PortIo, f: impl FnOnce(&Regs<'_>) -> Result<T>) -> Result<T> {
        let regs = Regs {
            io,
            addr: self.base + 5,
            data: self.base + 6,
        };
        io.outb(regs.addr, BANK_SELECT)?;
        let old_bank = io.inb(regs.data)?;
        let result = f(&regs);
        io.outb(regs.addr, BANK_SELECT)?;
        io.outb(regs.data, old_bank)?;
        result
    }

    fn write_mode(regs: &Regs<'_>, channel: usize, mode: u8) -> Result<()> {
        let old = regs.read(MODE[channel])?;
        let new = with_mode(old, mode);
        if new != old {
            regs.write(MODE[channel], new)?;
        }
        match regs.read(MODE[channel])? {
            got if got == new => Ok(()),
            got => Err(mismatch(channel, "mode", got, new)),
        }
    }

    fn write_duty(regs: &Regs<'_>, channel: usize, duty: u8) -> Result<()> {
        regs.write(DUTY[channel], duty)?;
        match regs.read(DUTY[channel])? {
            got if got == duty => Ok(()),
            got => Err(mismatch(channel, "duty", got, duty)),
        }
    }

    fn check(&self, channel: usize) -> Result<()> {
        if self.controllable(channel) {
            Ok(())
        } else {
            Err(no_output(channel))
        }
    }
}

impl FanChip for Nct677x {
    fn name(&self) -> &'static str {
        self.name
    }

    fn channels(&self) -> usize {
        self.fans
    }

    fn controllable(&self, channel: usize) -> bool {
        channel < self.fans
    }

    fn read_rpms(&self, io: &dyn PortIo) -> Result<Vec<Option<u32>>> {
        self.with_regs(io, |regs| {
            RPM[..self.fans]
                .iter()
                .map(|&reg| Ok(decode_rpm(regs.read(reg)?, regs.read(reg + 1)?)))
                .collect()
        })
    }

    fn read_duties(&self, io: &dyn PortIo) -> Result<Vec<Option<u8>>> {
        self.with_regs(io, |regs| {
            RUNNING[..self.fans]
                .iter()
                .map(|&reg| regs.read(reg).map(Some))
                .collect()
        })
    }

    fn read_output(&self, io: &dyn PortIo, channel: usize) -> Result<FanOutput> {
        self.check(channel)?;
        self.with_regs(io, |regs| {
            let mode = regs.read(MODE[channel])? >> 4;
            Ok(FanOutput {
                manual: mode == MODE_MANUAL,
                duty: regs.read(DUTY[channel])?,
                mode,
            })
        })
    }

    fn save(&self, io: &dyn PortIo, channel: usize) -> Result<Vec<u8>> {
        let out = self.read_output(io, channel)?;
        Ok(vec![out.mode, out.duty])
    }

    fn set_duty(&mut self, io: &dyn PortIo, channel: usize, duty: u8) -> Result<()> {
        self.check(channel)?;
        self.with_regs(io, |regs| {
            Self::write_mode(regs, channel, MODE_MANUAL)?;
            Self::write_duty(regs, channel, duty)
        })
    }

    fn restore(&mut self, io: &dyn PortIo, channel: usize, saved: &[u8]) -> Result<()> {
        self.check(channel)?;
        let &[mode, duty] = saved else {
            return Err(bad_state(channel));
        };
        self.with_regs(io, |regs| {
            Self::write_mode(regs, channel, mode)?;
            // In the other modes the chip writes this register itself.
            if mode == MODE_MANUAL {
                Self::write_duty(regs, channel, duty)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{FakeIo, FakeLayout, BASE};
    use super::*;

    #[test]
    fn identifies_chips_with_revision_bits() {
        // Seen on an ASUS TUF GAMING B560-PLUS WIFI.
        assert_eq!(identify(0xD42B), Some(("NCT6798D", 7)));
        assert_eq!(identify(0xD423).unwrap().0, "NCT6796D");
        assert_eq!(identify(0xD42F).unwrap().0, "NCT6798D");
        for other in [0xFFFF, 0x0000, 0x9090, 0x8688, 0xD592, 0xD441] {
            assert_eq!(identify(other), None);
        }
        assert!(has_io_space_lock(0xD42B) && !has_io_space_lock(0xC562));
    }

    #[test]
    fn takes_over_and_restores_keeping_the_curve_bits_and_bank() {
        let io = FakeIo::new(
            FakeLayout::Nuvoton,
            &[(0x202, 0x43), (0x209, 90), (0x4E, 3)],
        );
        let mut chip = Nct677x::new(0xD42B, BASE).unwrap();
        let saved = chip.save(&io, 1).unwrap();
        chip.set_duty(&io, 1, 200).unwrap();
        assert_eq!((io.get(0x202), io.get(0x209), io.get(0x4E)), (0x03, 200, 3));
        assert!(chip.read_output(&io, 1).unwrap().manual);
        chip.restore(&io, 1, &saved).unwrap();
        assert_eq!(io.get(0x202), 0x43);
        assert!(chip.restore(&io, 1, &[1]).is_err());
        assert!(chip.set_duty(&io, 7, 1).is_err());
    }

    #[test]
    fn reports_a_write_that_did_not_stick() {
        let mut io = FakeIo::new(FakeLayout::Nuvoton, &[(0x102, 0x40)]);
        io.stuck = vec![0x102];
        let mut chip = Nct677x::new(0xD42B, BASE).unwrap();
        assert!(chip.set_duty(&io, 0, 200).is_err());
    }

    #[test]
    fn decodes_rpm() {
        assert_eq!(decode_rpm(0x04, 0x70), Some(1136));
        assert_eq!(decode_rpm(0, 0), Some(0));
        assert_eq!(decode_rpm(0xFF, 0xFF), None);
    }
}
