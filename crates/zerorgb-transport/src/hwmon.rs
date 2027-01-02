//! CPU temperature and motherboard fans from the kernel's hwmon drivers (Linux). Reading needs no
//! root. Fans need the board's Super-IO driver (`nct6775`, `it87`, `nct6687`...) to be loaded;
//! controlling them needs write access to `pwmN` and `pwmN_enable`, which the udev rules give to
//! the `zerorgb` group.

use std::path::{Path, PathBuf};

use zerorgb_core::{Error, Result};

use crate::superio::{
    bad_state, mismatch, no_output, CombinedFans, FanController, FanOutput, SlotReport,
};
use crate::sysfs::{self, FanChipDir};

const HWMON_DIR: &str = "/sys/class/hwmon";

fn read_number(path: &Path) -> Result<i64> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::Transport(format!("{}: {e}", path.display())))?;
    text.trim()
        .parse()
        .map_err(|e| Error::Transport(format!("{}: {e}", path.display())))
}

/// CPU package temperature.
pub struct HwmonCpuTemp {
    driver: String,
    input: PathBuf,
}

impl HwmonCpuTemp {
    pub fn open() -> Result<Self> {
        let (driver, input) = sysfs::cpu_temp_input(Path::new(HWMON_DIR))
            .ok_or_else(|| Error::NotFound("no CPU temperature driver in hwmon".into()))?;
        Ok(Self { driver, input })
    }

    pub fn name(&self) -> &str {
        &self.driver
    }

    pub fn read_celsius(&self) -> Result<f32> {
        Ok(read_number(&self.input)? as f32 / 1000.0)
    }
}

/// `pwmN_enable`: run at the duty in `pwmN`. Other values are the chip's automatic modes, or 0 for
/// full speed.
const ENABLE_MANUAL: u8 = 1;
const NO_ACCESS: &str = "no permission to control the fans; install the zerorgb udev rules and \
                         add your user to the zerorgb group";

fn read_byte(path: &Path) -> Result<u8> {
    u8::try_from(read_number(path)?)
        .map_err(|_| Error::Transport(format!("{}: value out of range", path.display())))
}

fn write_byte(path: &Path, value: u8) -> Result<()> {
    std::fs::write(path, value.to_string()).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            Error::PermissionDenied(NO_ACCESS.into())
        } else {
            Error::Transport(format!("{}: {e}", path.display()))
        }
    })
}

/// Motherboard fans behind one kernel driver, which hides the differences between chips. The
/// DC/PWM type (`pwmN_mode`) is never touched: the wrong one can stop a fan.
struct HwmonFans {
    chip: FanChipDir,
}

impl HwmonFans {
    fn file(&self, prefix: &str, channel: usize, suffix: &str) -> PathBuf {
        self.chip
            .dir
            .join(format!("{prefix}{}{suffix}", channel + 1))
    }

    fn pwm(&self, channel: usize) -> PathBuf {
        self.file("pwm", channel, "")
    }

    fn enable(&self, channel: usize) -> PathBuf {
        self.file("pwm", channel, "_enable")
    }

    fn check(&self, channel: usize) -> Result<()> {
        if self.controllable(channel) {
            Ok(())
        } else {
            Err(no_output(channel))
        }
    }

    fn write_enable(&self, channel: usize, mode: u8) -> Result<()> {
        let path = self.enable(channel);
        if read_byte(&path)? != mode {
            write_byte(&path, mode)?;
        }
        match read_byte(&path)? {
            got if got == mode => Ok(()),
            got => Err(mismatch(channel, "mode", got, mode)),
        }
    }
}

impl FanController for HwmonFans {
    fn chip_name(&self) -> &str {
        &self.chip.driver
    }

    fn channels(&self) -> usize {
        self.chip.channels
    }

    fn controllable(&self, channel: usize) -> bool {
        self.chip.super_io && self.pwm(channel).is_file() && self.enable(channel).is_file()
    }

    fn read_rpms(&self) -> Result<Vec<Option<u32>>> {
        let rpms: Vec<Option<u32>> = (0..self.chip.channels)
            .map(|i| u32::try_from(read_number(&self.file("fan", i, "_input")).ok()?).ok())
            .collect();
        if rpms.iter().all(Option::is_none) {
            return Err(Error::Transport(format!(
                "{}: no fan readable",
                self.chip.driver
            )));
        }
        Ok(rpms)
    }

    fn read_duties(&self) -> Result<Vec<Option<u8>>> {
        Ok((0..self.chip.channels)
            .map(|i| read_byte(&self.pwm(i)).ok())
            .collect())
    }

    fn read_output(&self, channel: usize) -> Result<FanOutput> {
        self.check(channel)?;
        let mode = read_byte(&self.enable(channel))?;
        Ok(FanOutput {
            manual: mode == ENABLE_MANUAL,
            duty: read_byte(&self.pwm(channel))?,
            mode,
        })
    }

    fn save(&self, channel: usize) -> Result<Vec<u8>> {
        let out = self.read_output(channel)?;
        Ok(vec![out.mode, out.duty])
    }

    fn set_duty(&mut self, channel: usize, duty: u8) -> Result<()> {
        self.check(channel)?;
        self.write_enable(channel, ENABLE_MANUAL)?;
        write_byte(&self.pwm(channel), duty)
    }

    fn restore(&mut self, channel: usize, saved: &[u8]) -> Result<()> {
        let &[mode, duty] = saved else {
            return Err(bad_state(channel));
        };
        self.check(channel)?;
        // Some drivers refuse a duty outside manual mode.
        if read_byte(&self.enable(channel))? == ENABLE_MANUAL {
            write_byte(&self.pwm(channel), duty)?;
        }
        self.write_enable(channel, mode)
    }
}

/// The motherboard's fans.
pub fn open_fan_controller() -> Result<Box<dyn FanController>> {
    open_in(Path::new(HWMON_DIR))
}

fn open_in(dir: &Path) -> Result<Box<dyn FanController>> {
    let mut parts: Vec<Box<dyn FanController>> = sysfs::mobo_fan_chips(dir)
        .into_iter()
        .map(|chip| Box::new(HwmonFans { chip }) as Box<dyn FanController>)
        .collect();
    match parts.len() {
        0 => Err(Error::NotFound("no motherboard fan driver in hwmon".into())),
        1 => Ok(parts.remove(0)),
        _ => Ok(Box::new(CombinedFans::new(parts))),
    }
}

/// The kernel drivers that provide the fans; it does not tell ports and chip ids.
#[allow(clippy::unnecessary_wraps, reason = "can fail on Windows")]
pub fn super_io_slots() -> Result<Vec<SlotReport>> {
    Ok(sysfs::mobo_fan_chips(Path::new(HWMON_DIR))
        .into_iter()
        .map(|chip| SlotReport {
            port: 0,
            id: 0,
            name: Some(chip.driver),
            base: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sysfs::tests::Tree;

    #[test]
    fn takes_over_and_restores() {
        let t = Tree::new("hwmon-pwm");
        t.write("hwmon3/name", "nct6798");
        t.write("hwmon3/fan1_input", "0");
        t.write("hwmon3/fan2_input", "1200");
        t.write("hwmon3/pwm2", "90");
        t.write("hwmon3/pwm2_enable", "5");
        t.write("hwmon3/pwm2_mode", "1");
        let mut fans = open_in(&t.0).unwrap();
        assert!(!fans.controllable(0) && fans.controllable(1));
        assert_eq!(fans.read_duties().unwrap(), [None, Some(90)]);
        let saved = fans.save(1).unwrap();
        fans.set_duty(1, 200).unwrap();
        let now = fans.read_output(1).unwrap();
        assert!(now.manual && now.duty == 200);
        fans.restore(1, &saved).unwrap();
        assert_eq!(fans.save(1).unwrap(), saved);
        assert!(fans.set_duty(0, 1).is_err());
    }

    #[test]
    fn chips_that_are_no_super_io_are_read_only() {
        let t = Tree::new("hwmon-other");
        t.write("hwmon0/name", "thinkpad");
        t.write("hwmon0/fan1_input", "2000");
        t.write("hwmon0/pwm1", "90");
        t.write("hwmon0/pwm1_enable", "2");
        let fans = open_in(&t.0).unwrap();
        assert!(!fans.controllable(0));
        assert_eq!(fans.read_rpms().unwrap(), [Some(2000)]);
    }
}
