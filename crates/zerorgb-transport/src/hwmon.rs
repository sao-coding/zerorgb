//! CPU temperature and motherboard fan speeds from the kernel's hwmon drivers (Linux). Plain
//! read-only sysfs files: no root needed. Fan speeds need the board's Super-IO driver
//! (`nct6775`, `it87`...) to be loaded.

use std::path::{Path, PathBuf};

use zerorgb_core::{Error, Result};

use crate::sysfs;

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

/// Motherboard fan speeds.
pub struct HwmonMoboFans {
    driver: String,
    inputs: Vec<Option<PathBuf>>,
}

impl HwmonMoboFans {
    pub fn open() -> Result<Self> {
        let (driver, inputs) = sysfs::mobo_fan_inputs(Path::new(HWMON_DIR))
            .ok_or_else(|| Error::NotFound("no motherboard fan driver in hwmon".into()))?;
        Ok(Self { driver, inputs })
    }

    pub fn chip_name(&self) -> &str {
        &self.driver
    }

    /// RPM of each fan input by index (fan 1 is index 0); `None` where there is no reading.
    pub fn read_rpms(&self) -> Result<Vec<Option<u32>>> {
        let rpms: Vec<Option<u32>> = self
            .inputs
            .iter()
            .map(|p| u32::try_from(read_number(p.as_deref()?).ok()?).ok())
            .collect();
        if rpms.iter().all(Option::is_none) {
            return Err(Error::Transport(format!(
                "{}: no fan readable",
                self.driver
            )));
        }
        Ok(rpms)
    }
}
