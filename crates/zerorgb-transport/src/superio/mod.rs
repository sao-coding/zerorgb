//! Motherboard fan controllers: the interface the rest of the app uses, and the register level of
//! the Super-IO chips that carry them. The chip modules do all their I/O through [`PortIo`], so
//! they can be tested without hardware.

use zerorgb_core::{Error, Result};

pub mod it87;
pub mod nct668x;
pub mod nct677x;

/// How one fan output is controlled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanOutput {
    /// Runs at the duty it was told instead of the firmware's own curve.
    pub manual: bool,
    /// Duty it was told, 0..=255. Meaningless while the firmware is in control.
    pub duty: u8,
    /// The chip's raw control value, for diagnostics.
    pub mode: u8,
}

/// The fan headers of a motherboard. Channels are 0-based; channel N is the chip's tachometer
/// input N and, where it has one, its output N.
pub trait FanController: Send {
    /// Identifies the hardware, e.g. `NCT6798D` or `IT8689E+IT87952E`.
    fn chip_name(&self) -> &str;
    fn channels(&self) -> usize;
    /// Whether the channel has an output we know how to drive on this board.
    fn controllable(&self, channel: usize) -> bool;
    /// What the chip's documentation calls the header.
    fn label(&self, _channel: usize) -> Option<&'static str> {
        None
    }
    fn is_pump(&self, _channel: usize) -> bool {
        false
    }
    /// RPM by channel; `None` where there is no reading.
    fn read_rpms(&self) -> Result<Vec<Option<u32>>>;
    /// Duty (0..=255) each output is running at, whoever controls it; `None` if the chip does
    /// not tell.
    fn read_duties(&self) -> Result<Vec<Option<u8>>>;
    fn read_output(&self, channel: usize) -> Result<FanOutput>;
    /// Everything [`Self::restore`] needs to undo [`Self::set_duty`].
    fn save(&self, channel: usize) -> Result<Vec<u8>>;
    /// Take the output over and run it at `duty`. Fails when the chip does not read back what
    /// was written.
    fn set_duty(&mut self, channel: usize, duty: u8) -> Result<()>;
    fn restore(&mut self, channel: usize, saved: &[u8]) -> Result<()>;
    /// Some outputs are driven by a second firmware that has to be paused before they can be
    /// controlled.
    fn has_ec_firmware(&self) -> bool {
        false
    }
    /// Make the outputs behind that firmware controllable.
    fn allow_ec_pause(&mut self, _allow: bool) {}
}

/// Byte access to I/O ports.
pub trait PortIo {
    fn inb(&self, port: u16) -> Result<u8>;
    fn outb(&self, port: u16, value: u8) -> Result<()>;
}

/// Register level of one chip. The caller holds the ISA bus during every call.
pub trait FanChip: Send {
    fn name(&self) -> &'static str;
    fn channels(&self) -> usize;
    fn controllable(&self, channel: usize) -> bool;
    fn label(&self, _channel: usize) -> Option<&'static str> {
        None
    }
    fn is_pump(&self, _channel: usize) -> bool {
        false
    }
    fn read_rpms(&self, io: &dyn PortIo) -> Result<Vec<Option<u32>>>;
    fn read_duties(&self, io: &dyn PortIo) -> Result<Vec<Option<u8>>>;
    fn read_output(&self, io: &dyn PortIo, channel: usize) -> Result<FanOutput>;
    fn save(&self, io: &dyn PortIo, channel: usize) -> Result<Vec<u8>>;
    fn set_duty(&mut self, io: &dyn PortIo, channel: usize, duty: u8) -> Result<()>;
    fn restore(&mut self, io: &dyn PortIo, channel: usize, saved: &[u8]) -> Result<()>;
    fn has_ec_firmware(&self) -> bool {
        false
    }
    fn allow_ec_pause(&mut self, _allow: bool) {}
}

/// Make and model of the motherboard, from the SMBIOS.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardInfo {
    pub vendor: String,
    pub product: String,
    pub bios_version: String,
}

/// One Super-IO slot as found, whether we support the chip or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotReport {
    /// Configuration port, 0x2E or 0x4E (0 where the kernel hides it).
    pub port: u16,
    pub id: u16,
    pub name: Option<String>,
    /// Base port of the hardware monitor.
    pub base: Option<u16>,
}

/// Several controllers as one; the channels follow each other.
pub struct CombinedFans {
    name: String,
    parts: Vec<Box<dyn FanController>>,
}

impl CombinedFans {
    /// `parts` must not be empty.
    pub fn new(parts: Vec<Box<dyn FanController>>) -> Self {
        let names: Vec<&str> = parts.iter().map(|p| p.chip_name()).collect();
        Self {
            name: names.join("+"),
            parts,
        }
    }

    /// The part a channel belongs to, and its number there.
    fn locate(&self, channel: usize) -> Option<(usize, usize)> {
        let mut rest = channel;
        for (i, part) in self.parts.iter().enumerate() {
            if rest < part.channels() {
                return Some((i, rest));
            }
            rest -= part.channels();
        }
        None
    }

    fn part(&self, channel: usize) -> Result<(&dyn FanController, usize)> {
        let (i, ch) = self.locate(channel).ok_or_else(|| no_output(channel))?;
        Ok((self.parts[i].as_ref(), ch))
    }

    fn part_mut(&mut self, channel: usize) -> Result<(&mut Box<dyn FanController>, usize)> {
        let (i, ch) = self.locate(channel).ok_or_else(|| no_output(channel))?;
        Ok((&mut self.parts[i], ch))
    }

    /// Readings of all parts. One busy part does not hide the others.
    fn gather<T: Clone>(
        &self,
        read: impl Fn(&dyn FanController) -> Result<Vec<Option<T>>>,
    ) -> Result<Vec<Option<T>>> {
        let mut out = Vec::new();
        let mut error = None;
        let mut any = false;
        for part in &self.parts {
            match read(part.as_ref()) {
                Ok(mut values) => {
                    any = true;
                    values.resize(part.channels(), None);
                    out.extend(values);
                }
                Err(e) => {
                    out.extend(vec![None; part.channels()]);
                    error = Some(e);
                }
            }
        }
        match error {
            Some(e) if !any => Err(e),
            _ => Ok(out),
        }
    }
}

impl FanController for CombinedFans {
    fn chip_name(&self) -> &str {
        &self.name
    }
    fn channels(&self) -> usize {
        self.parts.iter().map(|p| p.channels()).sum()
    }
    fn controllable(&self, channel: usize) -> bool {
        self.part(channel).is_ok_and(|(p, ch)| p.controllable(ch))
    }
    fn label(&self, channel: usize) -> Option<&'static str> {
        self.part(channel).ok().and_then(|(p, ch)| p.label(ch))
    }
    fn is_pump(&self, channel: usize) -> bool {
        self.part(channel).is_ok_and(|(p, ch)| p.is_pump(ch))
    }
    fn read_rpms(&self) -> Result<Vec<Option<u32>>> {
        self.gather(|p| p.read_rpms())
    }
    fn read_duties(&self) -> Result<Vec<Option<u8>>> {
        self.gather(|p| p.read_duties())
    }
    fn read_output(&self, channel: usize) -> Result<FanOutput> {
        let (p, ch) = self.part(channel)?;
        p.read_output(ch)
    }
    fn save(&self, channel: usize) -> Result<Vec<u8>> {
        let (p, ch) = self.part(channel)?;
        p.save(ch)
    }
    fn set_duty(&mut self, channel: usize, duty: u8) -> Result<()> {
        let (p, ch) = self.part_mut(channel)?;
        p.set_duty(ch, duty)
    }
    fn restore(&mut self, channel: usize, saved: &[u8]) -> Result<()> {
        let (p, ch) = self.part_mut(channel)?;
        p.restore(ch, saved)
    }
    fn has_ec_firmware(&self) -> bool {
        self.parts.iter().any(|p| p.has_ec_firmware())
    }
    fn allow_ec_pause(&mut self, allow: bool) {
        for p in &mut self.parts {
            p.allow_ec_pause(allow);
        }
    }
}

pub(crate) fn no_output(channel: usize) -> Error {
    Error::NotFound(format!("fan output {}", channel + 1))
}

/// The chip read back something else than we wrote.
pub(crate) fn mismatch(channel: usize, what: &str, got: u8, want: u8) -> Error {
    Error::Transport(format!(
        "fan output {}: {what} reads {got:#04x} after writing {want:#04x}",
        channel + 1
    ))
}

pub(crate) fn bad_state(channel: usize) -> Error {
    Error::Other(format!("fan output {}: unusable saved state", channel + 1))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    /// Index/data port pair over a register map, the way all supported chips work.
    #[derive(Default)]
    pub(crate) struct FakeIo {
        pub regs: RefCell<HashMap<u16, u8>>,
        pub log: RefCell<Vec<(u16, u8)>>,
        index: Cell<u8>,
        page: Cell<u8>,
        pub layout: FakeLayout,
        /// Registers that ignore writes.
        pub stuck: Vec<u16>,
    }

    #[derive(Default, Clone, Copy, PartialEq)]
    pub(crate) enum FakeLayout {
        /// Page register at +4, index at +5, data at +6.
        #[default]
        Paged,
        /// Index at +5, data at +6; bank in register 0x4E.
        Nuvoton,
        /// Index at +5, data at +6; bank in bits 6:5 of register 0x06.
        Ite,
    }

    pub(crate) const BASE: u16 = 0xA20;

    impl FakeIo {
        pub fn new(layout: FakeLayout, regs: &[(u16, u8)]) -> Self {
            Self {
                regs: RefCell::new(regs.iter().copied().collect()),
                layout,
                ..Self::default()
            }
        }
        pub fn get(&self, reg: u16) -> u8 {
            self.regs.borrow().get(&reg).copied().unwrap_or(0)
        }
        fn address(&self) -> u16 {
            let index = u16::from(self.index.get());
            match self.layout {
                FakeLayout::Paged => (u16::from(self.page.get()) << 8) | index,
                FakeLayout::Nuvoton if index == 0x4E => index,
                FakeLayout::Nuvoton => (u16::from(self.get(0x4E)) << 8) | index,
                FakeLayout::Ite if index == 0x06 => index,
                FakeLayout::Ite => (u16::from((self.get(0x06) >> 5) & 3) << 8) | index,
            }
        }
    }

    impl PortIo for FakeIo {
        fn inb(&self, port: u16) -> Result<u8> {
            Ok(match port - BASE {
                4 => self.page.get(),
                5 => self.index.get(),
                6 => self.get(self.address()),
                _ => 0xFF,
            })
        }
        fn outb(&self, port: u16, value: u8) -> Result<()> {
            match port - BASE {
                4 => self.page.set(value),
                5 => self.index.set(value),
                6 => {
                    let reg = self.address();
                    self.log.borrow_mut().push((reg, value));
                    if !self.stuck.contains(&reg) {
                        self.regs.borrow_mut().insert(reg, value);
                    }
                }
                _ => panic!("write to port {port:#x}"),
            }
            Ok(())
        }
    }

    struct Part(&'static str, usize, Vec<(usize, u8)>, bool);
    impl FanController for Part {
        fn chip_name(&self) -> &str {
            self.0
        }
        fn channels(&self) -> usize {
            self.1
        }
        fn controllable(&self, _: usize) -> bool {
            true
        }
        fn read_rpms(&self) -> Result<Vec<Option<u32>>> {
            if self.3 {
                return Err(Error::Other("busy".into()));
            }
            Ok(vec![Some(100); self.1])
        }
        fn read_duties(&self) -> Result<Vec<Option<u8>>> {
            Ok(vec![])
        }
        fn read_output(&self, channel: usize) -> Result<FanOutput> {
            Err(no_output(channel))
        }
        fn save(&self, channel: usize) -> Result<Vec<u8>> {
            Ok(vec![channel as u8])
        }
        fn set_duty(&mut self, channel: usize, duty: u8) -> Result<()> {
            self.2.push((channel, duty));
            Ok(())
        }
        fn restore(&mut self, _: usize, _: &[u8]) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn combined_channels_follow_each_other() {
        let mut c = CombinedFans::new(vec![
            Box::new(Part("A", 6, vec![], true)),
            Box::new(Part("B", 3, vec![], false)),
        ]);
        assert_eq!((c.chip_name(), c.channels()), ("A+B", 9));
        assert_eq!(c.save(5).unwrap(), [5]);
        assert_eq!(c.save(7).unwrap(), [1]);
        assert!(c.set_duty(9, 1).is_err());
        // A busy chip reads as "no value"; the numbering stays.
        let rpms = c.read_rpms().unwrap();
        assert_eq!((rpms[5], rpms[6], rpms.len()), (None, Some(100), 9));
        assert_eq!(c.read_duties().unwrap().len(), 9);
    }
}
