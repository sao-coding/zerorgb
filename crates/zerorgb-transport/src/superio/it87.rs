//! ITE IT86xx / IT87xx environment controllers (Gigabyte, some ASRock and other boards).
//!
//! Register map, chip features and the override / restore order adapted from the Linux driver
//! `it87` by Jean Delvare, Guenter Roeck, Frank Crawford and contributors
//! (<https://github.com/frankcrawford/it87>, SPDX-License-Identifier: GPL-2.0-or-later); adapted
//! for `zerorgb` (AGPL-3.0-or-later). Chips without a separate duty register (before the IT8721F)
//! are left out.
//!
//! Not tested on real hardware yet.

use std::collections::{BTreeMap, BTreeSet};

use zerorgb_core::{Error, Result};

use super::{bad_state, mismatch, no_output, FanChip, FanOutput, PortIo};

const BANK: u8 = 0x06;
const BANK_MASK: u8 = 0x60;
const FAN_DIV: u8 = 0x0B;
const FAN_16BIT: u8 = 0x0C;
const MAIN_CTRL: u8 = 0x13;
const FAN_CTL: u8 = 0x14;
const VENDOR_ID: u8 = 0x58;
const AUTOMATIC: u8 = 0x80;

/// Tachometer low and high bytes.
const TACH: [(u8, u8); 6] = [
    (0x0D, 0x18),
    (0x0E, 0x19),
    (0x0F, 0x1A),
    (0x80, 0x81),
    (0x82, 0x83),
    (0x4C, 0x4D),
];
const TACH6_ALT: (u8, u8) = (0x93, 0x94);
const CTRL: [u8; 6] = [0x15, 0x16, 0x17, 0x7F, 0xA7, 0xAF];
const CTRL_ALT: [u8; 6] = [0x15, 0x16, 0x17, 0x1E, 0x1F, 0x92];
const DUTY: [u8; 6] = [0x63, 0x6B, 0x73, 0x7B, 0xA3, 0xAB];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Model {
    name: &'static str,
    fans: usize,
    outputs: usize,
    /// Outputs 1-3 have an on/off bit in the main control register.
    on_off: bool,
    /// Has register banks.
    banks: bool,
    /// Fan 4-6 registers as on the IT8665E.
    alt_regs: bool,
    /// Output 6 can be disabled.
    optional_sixth: bool,
}

fn model(id: u16) -> Option<Model> {
    let (name, fans, outputs) = match id {
        0x8603 => ("IT8603E", 3, 3),
        0x8606 => ("IT8606E", 3, 3),
        0x8607 => ("IT8607E", 3, 3),
        0x8613 => ("IT8613E", 5, 5),
        0x8620 => ("IT8620E", 6, 6),
        0x8622 => ("IT8622E", 5, 5),
        0x8625 => ("IT8625E", 6, 6),
        0x8628 => ("IT8628E", 6, 6),
        0x8655 => ("IT8655E", 3, 3),
        0x8665 => ("IT8665E", 6, 6),
        0x8686 => ("IT8686E", 6, 6),
        0x8688 => ("IT8688E", 6, 6),
        0x8689 => ("IT8689E", 6, 6),
        0x8695 => ("IT87952E", 3, 3),
        0x8696 => ("IT8696E", 6, 6),
        0x8698 => ("IT8698E", 6, 6),
        0x8721 => ("IT8721F", 5, 3),
        0x8728 => ("IT8728F", 5, 3),
        0x8733 => ("IT8792E", 3, 3),
        0x8771 => ("IT8771E", 3, 3),
        0x8772 => ("IT8772E", 3, 3),
        0x8790 => ("IT8790E", 3, 3),
        _ => return None,
    };
    Some(Model {
        name,
        fans,
        outputs,
        on_off: matches!(
            id,
            0x8607 | 0x8620 | 0x8628 | 0x8695 | 0x8721 | 0x8728 | 0x8733 | 0x8771 | 0x8772 | 0x8790
        ),
        banks: matches!(
            id,
            0x8625 | 0x8655 | 0x8665 | 0x8686 | 0x8688 | 0x8689 | 0x8696 | 0x8698
        ),
        alt_regs: matches!(id, 0x8625 | 0x8665),
        optional_sixth: matches!(id, 0x8620 | 0x8686 | 0x8688 | 0x8689 | 0x8696 | 0x8698),
    })
}

pub fn identify(id: u16) -> Option<&'static str> {
    model(id).map(|m| m.name)
}

/// Chips Gigabyte uses as a second controller with its own fan firmware.
pub fn may_have_ec_firmware(id: u16) -> bool {
    matches!(id, 0x8695 | 0x8733 | 0x8790)
}

/// Enable byte of the fan firmware Gigabyte runs on the second controller. It rewrites the duty
/// registers all the time, so it has to be off while we control one of the outputs.
pub trait EcSwitch: Send {
    fn read(&self) -> Result<u8>;
    /// Returns once the firmware has settled.
    fn write(&self, value: u8) -> Result<()>;
}

/// State of an output before we touched it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Saved {
    ctrl: u8,
    duty: u8,
    main_on: bool,
    /// Enable bits of the extra curves (see [`It87::vectors`]).
    vectors: [u8; 4],
    /// Enable byte of the second firmware.
    ec: Option<u8>,
}

impl Saved {
    fn to_bytes(self) -> Vec<u8> {
        let mut out = vec![self.ctrl, self.duty, u8::from(self.main_on)];
        out.extend(self.vectors);
        out.extend(self.ec);
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (&[ctrl, duty, main_on, v0, v1, v2, v3], ec) = bytes.split_first_chunk::<7>()?;
        Some(Self {
            ctrl,
            duty,
            main_on: main_on != 0,
            vectors: [v0, v1, v2, v3],
            ec: ec.first().copied(),
        })
    }
}

pub struct It87 {
    model: Model,
    base: u16,
    /// Extra curves that stay active in manual mode unless disabled (IT8688E revision 2 and
    /// IT8689E on Gigabyte boards).
    vectors: bool,
    fan_enabled: [bool; 6],
    output_enabled: [bool; 6],
    ec: Option<Box<dyn EcSwitch>>,
    ec_allowed: bool,
    /// Value of the enable byte before we paused the firmware.
    ec_before: Option<u8>,
    /// Outputs we control.
    held: BTreeSet<usize>,
    /// Released outputs that only the paused firmware can drive; they wait at full speed.
    parked: BTreeMap<usize, Saved>,
}

/// Register access in bank 0 (or another one for the extra curves).
struct Regs<'a> {
    io: &'a dyn PortIo,
    base: u16,
    banks: bool,
}

impl Regs<'_> {
    fn raw_read(&self, reg: u8) -> Result<u8> {
        self.io.outb(self.base + 5, reg)?;
        self.io.inb(self.base + 6)
    }
    fn raw_write(&self, reg: u8, value: u8) -> Result<()> {
        self.io.outb(self.base + 5, reg)?;
        self.io.outb(self.base + 6, value)
    }
    /// Run `f` with the bank selected and put the previous one back.
    fn in_bank<T>(&self, bank: u8, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.banks {
            return f();
        }
        let old = self.raw_read(BANK)?;
        let new = (old & !BANK_MASK) | (bank << 5);
        if new == old {
            return f();
        }
        self.raw_write(BANK, new)?;
        let result = f();
        self.raw_write(BANK, old)?;
        result
    }
    fn read(&self, reg: u8) -> Result<u8> {
        self.in_bank(0, || self.raw_read(reg))
    }
    fn write(&self, reg: u8, value: u8) -> Result<()> {
        self.in_bank(0, || self.raw_write(reg, value))
    }
    fn write_checked(&self, channel: usize, what: &str, reg: u8, value: u8) -> Result<()> {
        self.write(reg, value)?;
        match self.read(reg)? {
            got if got == value => Ok(()),
            got => Err(mismatch(channel, what, got, value)),
        }
    }
}

/// Bank, register and enable bits of an output's extra curves.
fn vector_regs(channel: usize) -> [(u8, u8, u8); 4] {
    let n = channel as u8 * 0x10;
    [
        (2, 0x12 + n, 0x80),
        (2, 0x16 + n, 0x80),
        (2, 0x1A + n, 0x80),
        (3, 0x1C + n, 0x3F),
    ]
}

fn decode_rpm(low: u8, high: u8) -> Option<u32> {
    match u16::from_le_bytes([low, high]) {
        0 => None,
        0xFFFF => Some(0),
        count => Some(675_000 / u32::from(count)),
    }
}

impl It87 {
    /// `revision` is the low nibble of configuration register 0x22.
    pub fn new(
        io: &dyn PortIo,
        id: u16,
        revision: u8,
        base: u16,
        gigabyte: bool,
        ec: Option<Box<dyn EcSwitch>>,
    ) -> Result<Self> {
        let model = model(id).ok_or_else(|| Error::NotFound(format!("ITE chip {id:#06x}")))?;
        let regs = Regs {
            io,
            base,
            banks: model.banks,
        };
        let vendor = regs.read(VENDOR_ID)?;
        if !matches!(vendor, 0x90 | 0x7F) {
            return Err(Error::Transport(format!(
                "{}: unexpected vendor id {vendor:#04x}",
                model.name
            )));
        }
        let main = regs.read(MAIN_CTRL)?;
        let extra = regs.read(FAN_16BIT)?;
        let div = regs.read(FAN_DIV)?;
        let sixth = if model.alt_regs {
            div & 8 != 0
        } else {
            extra & 4 != 0
        };
        // All fans off with active-low polarity: a BIOS that never set up the fan outputs.
        let usable = regs.read(FAN_CTL)? & 0x87 != 0;
        let mut output_enabled = [usable; 6];
        output_enabled[5] &= !model.optional_sixth || div & 8 != 0;
        Ok(Self {
            model,
            base,
            vectors: gigabyte && (id == 0x8689 || (id == 0x8688 && revision >= 2)),
            fan_enabled: [
                main & 0x10 != 0,
                main & 0x20 != 0,
                main & 0x40 != 0,
                extra & 0x10 != 0,
                extra & 0x20 != 0,
                sixth,
            ],
            output_enabled,
            ec,
            ec_allowed: false,
            ec_before: None,
            held: BTreeSet::new(),
            parked: BTreeMap::new(),
        })
    }

    fn regs<'a>(&self, io: &'a dyn PortIo) -> Regs<'a> {
        Regs {
            io,
            base: self.base,
            banks: self.model.banks,
        }
    }

    fn has_output(&self, channel: usize) -> bool {
        channel < self.model.outputs && self.output_enabled[channel]
    }

    fn ctrl_reg(&self, channel: usize) -> u8 {
        if self.model.alt_regs {
            CTRL_ALT[channel]
        } else {
            CTRL[channel]
        }
    }

    fn on_off_bit(&self, channel: usize) -> Option<u8> {
        (self.model.on_off && channel < 3).then(|| 1 << channel)
    }

    fn set_on_off(&self, regs: &Regs<'_>, channel: usize, on: bool) -> Result<()> {
        let Some(bit) = self.on_off_bit(channel) else {
            return Ok(());
        };
        let old = regs.read(MAIN_CTRL)?;
        let new = if on { old | bit } else { old & !bit };
        if new != old {
            regs.write(MAIN_CTRL, new)?;
        }
        Ok(())
    }

    fn write_back(&self, regs: &Regs<'_>, channel: usize, saved: &Saved) -> Result<()> {
        regs.write_checked(channel, "duty", DUTY[channel], saved.duty)?;
        regs.write_checked(channel, "mode", self.ctrl_reg(channel), saved.ctrl)?;
        self.set_on_off(regs, channel, saved.main_on)?;
        if self.vectors {
            for ((bank, reg, _), value) in vector_regs(channel).into_iter().zip(saved.vectors) {
                regs.in_bank(bank, || regs.raw_write(reg, value))?;
            }
        }
        Ok(())
    }
}

impl FanChip for It87 {
    fn name(&self) -> &'static str {
        self.model.name
    }

    fn channels(&self) -> usize {
        self.model.fans.max(self.model.outputs)
    }

    fn controllable(&self, channel: usize) -> bool {
        self.has_output(channel) && (self.ec.is_none() || self.ec_allowed)
    }

    fn read_rpms(&self, io: &dyn PortIo) -> Result<Vec<Option<u32>>> {
        let regs = self.regs(io);
        (0..self.model.fans)
            .map(|i| {
                if !self.fan_enabled[i] {
                    return Ok(None);
                }
                let (low, high) = match i {
                    5 if self.model.alt_regs => TACH6_ALT,
                    _ => TACH[i],
                };
                Ok(decode_rpm(regs.read(low)?, regs.read(high)?))
            })
            .collect()
    }

    fn read_duties(&self, io: &dyn PortIo) -> Result<Vec<Option<u8>>> {
        // In automatic mode the duty register holds the start value of the curve instead.
        (0..self.model.outputs)
            .map(|i| {
                let out = self.read_output(io, i)?;
                Ok(out.manual.then_some(out.duty))
            })
            .collect()
    }

    fn read_output(&self, io: &dyn PortIo, channel: usize) -> Result<FanOutput> {
        if channel >= self.model.outputs {
            return Err(no_output(channel));
        }
        let regs = self.regs(io);
        let mode = regs.read(self.ctrl_reg(channel))?;
        let on = match self.on_off_bit(channel) {
            Some(bit) => regs.read(MAIN_CTRL)? & bit != 0,
            None => true,
        };
        Ok(FanOutput {
            manual: on && mode & AUTOMATIC == 0,
            duty: regs.read(DUTY[channel])?,
            mode,
        })
    }

    fn save(&self, io: &dyn PortIo, channel: usize) -> Result<Vec<u8>> {
        if let Some(saved) = self.parked.get(&channel) {
            return Ok(saved.to_bytes());
        }
        let now = self.read_output(io, channel)?;
        let regs = self.regs(io);
        let main_on = match self.on_off_bit(channel) {
            Some(bit) => regs.read(MAIN_CTRL)? & bit != 0,
            None => true,
        };
        let mut vectors = [0; 4];
        if self.vectors {
            for ((bank, reg, _), value) in vector_regs(channel).into_iter().zip(&mut vectors) {
                *value = regs.in_bank(bank, || regs.raw_read(reg))?;
            }
        }
        let ec = match (self.ec_before, &self.ec) {
            (Some(before), _) => Some(before),
            (None, Some(ec)) => Some(ec.read()?),
            (None, None) => None,
        };
        let saved = Saved {
            ctrl: now.mode,
            duty: now.duty,
            main_on,
            vectors,
            ec,
        };
        Ok(saved.to_bytes())
    }

    fn set_duty(&mut self, io: &dyn PortIo, channel: usize, duty: u8) -> Result<()> {
        if !self.controllable(channel) {
            return Err(no_output(channel));
        }
        self.held.insert(channel);
        if let (Some(ec), None) = (&self.ec, self.ec_before) {
            let before = ec.read()?;
            self.ec_before = Some(before);
            if before != 0 {
                if let Err(e) = ec.write(0) {
                    self.ec_before = None;
                    return Err(e);
                }
            }
        }
        self.parked.remove(&channel);
        let regs = self.regs(io);
        if self.vectors {
            for (bank, reg, bits) in vector_regs(channel) {
                regs.in_bank(bank, || {
                    let old = regs.raw_read(reg)?;
                    if old & bits != 0 {
                        regs.raw_write(reg, old & !bits)?;
                    }
                    Ok(())
                })?;
            }
        }
        // Duty first, so the output never runs at a left-over value.
        regs.write_checked(channel, "duty", DUTY[channel], duty)?;
        let ctrl = self.ctrl_reg(channel);
        let manual = regs.read(ctrl)? & !AUTOMATIC;
        regs.write_checked(channel, "mode", ctrl, manual)?;
        self.set_on_off(&regs, channel, true)
    }

    fn restore(&mut self, io: &dyn PortIo, channel: usize, saved: &[u8]) -> Result<()> {
        if channel >= self.model.outputs {
            return Err(no_output(channel));
        }
        let saved = Saved::from_bytes(saved).ok_or_else(|| bad_state(channel))?;
        let regs = self.regs(io);
        self.write_back(&regs, channel, &saved)?;
        self.held.remove(&channel);
        let (Some(ec), Some(before)) = (&self.ec, saved.ec) else {
            return Ok(());
        };
        if self.held.is_empty() {
            for (&other, state) in &self.parked {
                self.write_back(&regs, other, state)?;
            }
            if ec.read()? != before {
                ec.write(before)?;
            }
            self.parked.clear();
            self.ec_before = None;
        } else if before != 0 && saved.ctrl & AUTOMATIC == 0 {
            tracing::warn!(
                "{}: the board's fan firmware can only drive fan {} again once all fans of this \
                 chip are released; full speed until then",
                self.model.name,
                channel + 1
            );
            regs.write_checked(channel, "duty", DUTY[channel], 255)?;
            self.parked.insert(channel, saved);
        }
        Ok(())
    }

    fn has_ec_firmware(&self) -> bool {
        self.ec.is_some()
    }

    fn allow_ec_pause(&mut self, allow: bool) {
        self.ec_allowed = allow;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{FakeIo, FakeLayout, BASE};
    use super::*;
    use std::sync::{Arc, Mutex};

    const COMMON: [(u16, u8); 3] = [(0x58, 0x90), (0x13, 0x70), (0x14, 0x87)];

    fn io(extra: &[(u16, u8)]) -> FakeIo {
        let regs: Vec<_> = COMMON.iter().chain(extra).copied().collect();
        FakeIo::new(FakeLayout::Ite, &regs)
    }

    fn snapshot(io: &FakeIo) -> Vec<(u16, u8)> {
        let mut regs: Vec<_> = io.regs.borrow().iter().map(|(&r, &v)| (r, v)).collect();
        regs.sort_unstable();
        regs
    }

    struct FakeEc(Arc<Mutex<u8>>);
    impl EcSwitch for FakeEc {
        fn read(&self) -> Result<u8> {
            Ok(*self.0.lock().unwrap())
        }
        fn write(&self, value: u8) -> Result<()> {
            *self.0.lock().unwrap() = value;
            Ok(())
        }
    }

    #[test]
    fn override_and_restore_leave_no_trace() {
        // Left in bank 1 by somebody else; extra curves of output 2 are active.
        let io = io(&[
            (0x06, 0x20),
            (0x16, 0x8A),
            (0x6B, 40),
            (0x222, 0x95),
            (0x226, 0x15),
            (0x22A, 0),
            (0x32C, 0xC3),
        ]);
        let before = snapshot(&io);
        let mut chip = It87::new(&io, 0x8689, 1, BASE, true, None).unwrap();
        let saved = chip.save(&io, 1).unwrap();
        assert!(!chip.read_output(&io, 1).unwrap().manual);
        assert_eq!(chip.read_duties(&io).unwrap()[1], None);
        chip.set_duty(&io, 1, 128).unwrap();
        assert_eq!((io.get(0x16), io.get(0x6B)), (0x0A, 128));
        assert_eq!((io.get(0x222), io.get(0x32C)), (0x15, 0xC0));
        assert_eq!(chip.read_duties(&io).unwrap()[1], Some(128));
        chip.restore(&io, 1, &saved).unwrap();
        assert_eq!(snapshot(&io), before);
    }

    #[test]
    fn on_off_bit_is_restored() {
        let io = io(&[(0x15, 0x00), (0x63, 10)]);
        let mut chip = It87::new(&io, 0x8728, 1, BASE, false, None).unwrap();
        let saved = chip.save(&io, 0).unwrap();
        // Full speed: not "manual", whatever the control register says.
        assert!(!chip.read_output(&io, 0).unwrap().manual);
        chip.set_duty(&io, 0, 90).unwrap();
        assert_eq!(io.get(0x13), 0x71);
        chip.restore(&io, 0, &saved).unwrap();
        assert_eq!((io.get(0x13), io.get(0x63)), (0x70, 10));
        // Five fans, three outputs.
        assert_eq!(chip.channels(), 5);
        assert!(chip.controllable(2) && !chip.controllable(3));
    }

    #[test]
    fn refuses_unusable_setups() {
        let broken = FakeIo::new(FakeLayout::Ite, &[(0x58, 0x90), (0x14, 0x08)]);
        let chip = It87::new(&broken, 0x8688, 1, BASE, true, None).unwrap();
        assert!(!chip.controllable(0));
        let alien = FakeIo::new(FakeLayout::Ite, &[(0x58, 0x12)]);
        assert!(It87::new(&alien, 0x8688, 1, BASE, true, None).is_err());
        // Output 6 is switched off in the chip.
        let chip = It87::new(&io(&[]), 0x8688, 1, BASE, true, None).unwrap();
        assert!(chip.controllable(4) && !chip.controllable(5));
    }

    #[test]
    fn second_firmware_is_paused_only_while_needed() {
        let io = io(&[(0x15, 0x02), (0x63, 60), (0x16, 0x82), (0x6B, 50)]);
        let enable = Arc::new(Mutex::new(1));
        let ec = Box::new(FakeEc(Arc::clone(&enable)));
        let mut chip = It87::new(&io, 0x8695, 1, BASE, true, Some(ec)).unwrap();
        assert!(!chip.controllable(0));
        assert!(chip.set_duty(&io, 0, 100).is_err());
        assert_eq!(*enable.lock().unwrap(), 1);

        chip.allow_ec_pause(true);
        let first = chip.save(&io, 0).unwrap();
        chip.set_duty(&io, 0, 100).unwrap();
        let second = chip.save(&io, 1).unwrap();
        chip.set_duty(&io, 1, 110).unwrap();
        assert_eq!(*enable.lock().unwrap(), 0);

        // The firmware drove output 1 itself and is still paused: full speed until it is back.
        chip.restore(&io, 0, &first).unwrap();
        assert_eq!((*enable.lock().unwrap(), io.get(0x63)), (0, 255));
        assert_eq!(chip.save(&io, 0).unwrap(), first);
        chip.restore(&io, 1, &second).unwrap();
        assert_eq!((*enable.lock().unwrap(), io.get(0x63)), (1, 60));
        assert_eq!((io.get(0x16), io.get(0x6B)), (0x82, 50));
    }

    #[test]
    fn a_new_process_resumes_the_second_firmware() {
        let io = io(&[(0x15, 0x02), (0x63, 60)]);
        let enable = Arc::new(Mutex::new(1));
        let open = || {
            let ec = Box::new(FakeEc(Arc::clone(&enable)));
            It87::new(&io, 0x8695, 1, BASE, true, Some(ec)).unwrap()
        };
        let mut killed = open();
        killed.allow_ec_pause(true);
        let saved = killed.save(&io, 0).unwrap();
        killed.set_duty(&io, 0, 100).unwrap();
        drop(killed);
        // Not allowed any more, still restored.
        open().restore(&io, 0, &saved).unwrap();
        assert_eq!((*enable.lock().unwrap(), io.get(0x63)), (1, 60));
    }

    #[test]
    fn decodes_tachometer_counts() {
        assert_eq!(decode_rpm(0xA3, 0x02), Some(1000));
        assert_eq!(decode_rpm(0xFF, 0xFF), Some(0));
        assert_eq!(decode_rpm(0, 0), None);
    }
}
