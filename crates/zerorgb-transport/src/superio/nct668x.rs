//! Nuvoton NCT6683D / NCT6686D / NCT6687D, the embedded controllers of most MSI boards.
//!
//! Register map and configuration handshake adapted from the Linux driver `nct6687d` by Frederic
//! Boltz and contributors (<https://github.com/Fred78290/nct6687d>, SPDX-License-Identifier:
//! GPL-2.0-or-later), which derives from Guenter Roeck's `nct6683`; adapted for `zerorgb`
//! (AGPL-3.0-or-later).
//!
//! Not tested on real hardware yet.

use std::time::{Duration, Instant};

use zerorgb_core::{Error, Result};

use super::{bad_state, mismatch, no_output, BoardInfo, FanChip, FanOutput, PortIo};

const PAGE_SELECT: u8 = 0xFF;
const COMMAND: u16 = 0xA01;
const CFG_REQUEST: u8 = 0x80;
const CFG_DONE: u8 = 0x40;
const ENGINE_STATUS: u16 = 0xCF8;
const CFG_PHASE: u8 = 1 << 3;
const CFG_INVALID: u8 = 1 << 4;
const CFG_CHECK_DONE: u8 = 1 << 5;
const CFG_LOCK: u8 = 1 << 6;
/// The ISA bus is ours while we wait, so not for long.
const CFG_TIMEOUT: Duration = Duration::from_millis(500);

/// Registers of one header.
#[derive(Clone, Copy)]
struct Header {
    rpm: u16,
    /// Duty the output is running at.
    running: u16,
    /// Duty to run at in manual mode.
    target: u16,
    /// Register and bit that select manual mode.
    manual: (u16, u8),
}

const LABELS: [&str; 8] = [
    "CPU fan",
    "Pump fan",
    "System fan 1",
    "System fan 2",
    "System fan 3",
    "System fan 4",
    "System fan 5",
    "System fan 6",
];
const PUMP: usize = 1;

const fn header(rpm: u16, running: u16, target: u16, manual: (u16, u8)) -> Header {
    Header {
        rpm,
        running,
        target,
        manual,
    }
}

const CLASSIC: [Header; 8] = [
    header(0x140, 0x160, 0xA28, (0xA00, 1 << 0)),
    header(0x142, 0x161, 0xA29, (0xA00, 1 << 1)),
    header(0x144, 0x162, 0xA2A, (0xA00, 1 << 2)),
    header(0x146, 0x163, 0xA2B, (0xA00, 1 << 3)),
    header(0x148, 0x164, 0xA2C, (0xA00, 1 << 4)),
    header(0x14A, 0x165, 0xA2D, (0xA00, 1 << 5)),
    header(0x14C, 0x166, 0xA2E, (0xA00, 1 << 6)),
    header(0x14E, 0x167, 0xA2F, (0xA00, 1 << 7)),
];

/// The NCT6687D variant of MSI's 800 series boards: other registers for the system fans.
const SERIES_800: [Header; 8] = [
    header(0x140, 0x160, 0xA28, (0xA00, 1 << 0)),
    header(0x142, 0x161, 0xA29, (0xA00, 1 << 1)),
    header(0x15E, 0xE05, 0x265, (0x80F, 1 << 7)),
    header(0x15C, 0xE04, 0x264, (0x80F, 1 << 6)),
    header(0x15A, 0xE03, 0x263, (0x80F, 1 << 5)),
    header(0x158, 0xE02, 0x262, (0x80F, 1 << 4)),
    header(0x156, 0xE01, 0x261, (0x80F, 1 << 3)),
    header(0x154, 0xE00, 0x260, (0x80F, 1 << 2)),
];

pub fn identify(id: u16) -> Option<&'static str> {
    Some(match id & 0xFFF0 {
        0xC730 => "NCT6683D",
        0xD440 => "NCT6686D",
        0xD590 => "NCT6687D",
        _ => return None,
    })
}

fn is_msi(board: &BoardInfo) -> bool {
    let vendor = board.vendor.to_ascii_lowercase();
    vendor.contains("micro-star") || vendor.contains("msi")
}

fn is_800_series(board: &BoardInfo) -> bool {
    let product = board.product.to_ascii_uppercase();
    ["B840", "B850", "B860", "X870", "Z890"]
        .iter()
        .any(|chipset| product.contains(chipset))
}

pub struct Nct668x {
    name: &'static str,
    base: u16,
    headers: &'static [Header; 8],
    /// Other vendors wire and program this controller their own way; there we only read.
    writable: bool,
}

fn read(io: &dyn PortIo, base: u16, reg: u16) -> Result<u8> {
    select(io, base, reg)?;
    io.inb(base + 6)
}

fn write(io: &dyn PortIo, base: u16, reg: u16, value: u8) -> Result<()> {
    select(io, base, reg)?;
    io.outb(base + 6, value)
}

fn select(io: &dyn PortIo, base: u16, reg: u16) -> Result<()> {
    io.outb(base + 4, PAGE_SELECT)?;
    io.outb(base + 4, (reg >> 8) as u8)?;
    io.outb(base + 5, reg as u8)
}

impl Nct668x {
    pub fn new(id: u16, base: u16, board: &BoardInfo) -> Option<Self> {
        let name = identify(id)?;
        let msi = is_msi(board);
        let headers = if name == "NCT6687D" && msi && is_800_series(board) {
            &SERIES_800
        } else {
            &CLASSIC
        };
        Some(Self {
            name,
            base,
            headers,
            writable: msi,
        })
    }

    fn header(&self, channel: usize) -> Result<&'static Header> {
        self.headers
            .get(channel)
            .filter(|_| self.writable)
            .ok_or_else(|| no_output(channel))
    }

    /// Poll until `done`, which gets the engine status and the command register.
    fn wait(&self, io: &dyn PortIo, what: &str, done: impl Fn(u8, u8) -> bool) -> Result<u8> {
        let deadline = Instant::now() + CFG_TIMEOUT;
        loop {
            let status = read(io, self.base, ENGINE_STATUS)?;
            if done(status, read(io, self.base, COMMAND)?) {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(Error::Transport(format!("{}: {what} timed out", self.name)));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Change a header. The controller only accepts that inside a configuration phase; without
    /// it, it falls back to its own curve after a moment.
    fn configure(&self, io: &dyn PortIo, channel: usize, manual: bool, duty: u8) -> Result<()> {
        let unlocked = |status: u8| status & CFG_LOCK == 0 && status & CFG_PHASE != 0;
        let h = self.header(channel)?;
        if !unlocked(read(io, self.base, ENGINE_STATUS)?) {
            self.wait(io, "previous configuration", |status, command| {
                status & CFG_PHASE == 0 && command & CFG_REQUEST == 0
            })?;
            write(io, self.base, COMMAND, CFG_REQUEST)?;
        }
        let opened = self.wait(io, "configuration request", |status, _| unlocked(status));
        let written = opened.and_then(|_| {
            let (reg, bit) = h.manual;
            let old = read(io, self.base, reg)?;
            let new = if manual { old | bit } else { old & !bit };
            write(io, self.base, h.target, duty)?;
            write(io, self.base, reg, new)?;
            match read(io, self.base, h.target)? {
                got if got == duty => Ok(()),
                got => Err(mismatch(channel, "duty", got, duty)),
            }
        });
        // Close the phase even if something went wrong, so the controller goes on working. The
        // NCT6683D reportedly drops manual mode on the regular "done" command.
        let done = if self.name == "NCT6683D" { 0 } else { CFG_DONE };
        write(io, self.base, COMMAND, done)?;
        written?;
        let status = self.wait(io, "configuration check", |status, _| {
            status & CFG_CHECK_DONE != 0
        })?;
        if status & CFG_INVALID != 0 {
            return Err(Error::Transport(format!(
                "fan output {}: the controller rejected the configuration",
                channel + 1
            )));
        }
        match read(io, self.base, h.manual.0)? {
            got if (got & h.manual.1 != 0) == manual => Ok(()),
            got => Err(mismatch(
                channel,
                "mode",
                got,
                if manual { h.manual.1 } else { 0 },
            )),
        }
    }
}

impl FanChip for Nct668x {
    fn name(&self) -> &'static str {
        self.name
    }

    fn channels(&self) -> usize {
        self.headers.len()
    }

    fn controllable(&self, channel: usize) -> bool {
        self.header(channel).is_ok()
    }

    fn label(&self, channel: usize) -> Option<&'static str> {
        LABELS.get(channel).copied().filter(|_| self.writable)
    }

    fn is_pump(&self, channel: usize) -> bool {
        channel == PUMP
    }

    fn read_rpms(&self, io: &dyn PortIo) -> Result<Vec<Option<u32>>> {
        self.headers
            .iter()
            .map(|h| {
                let high = read(io, self.base, h.rpm)?;
                let low = read(io, self.base, h.rpm + 1)?;
                Ok((high != 0xFF).then(|| u32::from(u16::from_be_bytes([high, low]))))
            })
            .collect()
    }

    fn read_duties(&self, io: &dyn PortIo) -> Result<Vec<Option<u8>>> {
        self.headers
            .iter()
            .map(|h| read(io, self.base, h.running).map(Some))
            .collect()
    }

    fn read_output(&self, io: &dyn PortIo, channel: usize) -> Result<FanOutput> {
        // Also for boards we only read.
        let h = self
            .headers
            .get(channel)
            .ok_or_else(|| no_output(channel))?;
        let mode = read(io, self.base, h.manual.0)?;
        Ok(FanOutput {
            manual: mode & h.manual.1 != 0,
            duty: read(io, self.base, h.target)?,
            mode,
        })
    }

    fn save(&self, io: &dyn PortIo, channel: usize) -> Result<Vec<u8>> {
        let out = self.read_output(io, channel)?;
        Ok(vec![u8::from(out.manual), out.duty])
    }

    fn set_duty(&mut self, io: &dyn PortIo, channel: usize, duty: u8) -> Result<()> {
        let now = self.read_output(io, channel)?;
        if now.manual && now.duty == duty {
            return Ok(());
        }
        self.configure(io, channel, true, duty)
    }

    fn restore(&mut self, io: &dyn PortIo, channel: usize, saved: &[u8]) -> Result<()> {
        let &[manual, duty] = saved else {
            return Err(bad_state(channel));
        };
        self.configure(io, channel, manual != 0, duty)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{FakeIo, FakeLayout, BASE};
    use super::*;

    /// Registers whose content follows the configuration handshake.
    struct Engine {
        io: FakeIo,
        reject: bool,
    }

    impl Engine {
        fn new(regs: &[(u16, u8)]) -> Self {
            let io = FakeIo::new(FakeLayout::Paged, regs);
            io.regs.borrow_mut().insert(ENGINE_STATUS, CFG_LOCK);
            Self { io, reject: false }
        }
    }

    impl PortIo for Engine {
        fn inb(&self, port: u16) -> Result<u8> {
            self.io.inb(port)
        }
        fn outb(&self, port: u16, value: u8) -> Result<()> {
            let writes = self.io.log.borrow().len();
            self.io.outb(port, value)?;
            let log = self.io.log.borrow();
            if log.len() == writes {
                return Ok(());
            }
            let (reg, value) = log[writes];
            let open = self.io.get(ENGINE_STATUS) & CFG_PHASE != 0;
            if reg != COMMAND {
                assert!(open, "{reg:#x} written outside a configuration phase");
                return Ok(());
            }
            let status = if value & CFG_REQUEST != 0 {
                CFG_PHASE
            } else {
                CFG_LOCK | CFG_CHECK_DONE | if self.reject { CFG_INVALID } else { 0 }
            };
            self.io.regs.borrow_mut().insert(ENGINE_STATUS, status);
            Ok(())
        }
    }

    fn msi(product: &str) -> BoardInfo {
        BoardInfo {
            vendor: "Micro-Star International Co., Ltd.".into(),
            product: product.into(),
            bios_version: String::new(),
        }
    }

    #[test]
    fn takes_over_and_restores_through_the_handshake() {
        let io = Engine::new(&[(0xA00, 0x80), (0xA2A, 77)]);
        let mut chip =
            Nct668x::new(0xD592, BASE, &msi("MAG B650 TOMAHAWK WIFI (MS-7D75)")).unwrap();
        let saved = chip.save(&io, 2).unwrap();
        chip.set_duty(&io, 2, 150).unwrap();
        assert_eq!((io.io.get(0xA00), io.io.get(0xA2A)), (0x84, 150));
        // Repeating the value does not bother the controller.
        let writes = io.io.log.borrow().len();
        chip.set_duty(&io, 2, 150).unwrap();
        assert_eq!(io.io.log.borrow().len(), writes);
        chip.restore(&io, 2, &saved).unwrap();
        assert_eq!((io.io.get(0xA00), io.io.get(0xA2A)), (0x80, 77));
    }

    #[test]
    fn series_800_uses_its_own_system_fan_registers() {
        let io = Engine::new(&[(0x15E, 0x04), (0x15F, 0x4C)]);
        let mut chip =
            Nct668x::new(0xD592, BASE, &msi("MAG X870 TOMAHAWK WIFI (MS-7E51)")).unwrap();
        assert_eq!(chip.read_rpms(&io).unwrap()[2], Some(1100));
        chip.set_duty(&io, 2, 150).unwrap();
        assert_eq!((io.io.get(0x80F), io.io.get(0x265)), (0x80, 150));
        chip.set_duty(&io, 0, 99).unwrap();
        assert_eq!((io.io.get(0xA00), io.io.get(0xA28)), (1, 99));
    }

    #[test]
    fn reports_a_rejected_configuration() {
        let mut io = Engine::new(&[]);
        io.reject = true;
        let mut chip = Nct668x::new(0xD592, BASE, &msi("PRO Z690-A")).unwrap();
        assert!(chip.set_duty(&io, 0, 150).is_err());
        assert_eq!(io.io.get(COMMAND), CFG_DONE);
    }

    #[test]
    fn other_vendors_are_read_only() {
        let asrock = BoardInfo {
            vendor: "ASRock".into(),
            product: "B850I Lightning WiFi".into(),
            bios_version: String::new(),
        };
        let io = Engine::new(&[]);
        let mut chip = Nct668x::new(0xD441, BASE, &asrock).unwrap();
        assert!(!chip.controllable(0));
        assert!(chip.read_output(&io, 0).is_ok());
        assert!(chip.set_duty(&io, 0, 10).is_err());
        assert!(io.io.log.borrow().is_empty());
    }
}
