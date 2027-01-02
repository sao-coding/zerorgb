use std::path::Path;
use std::sync::Arc;

use zerorgb_core::transport::I2cBackend;
use zerorgb_core::{Error, Result};

use crate::i2c_dev::{I2cDevGpuBackend, I2cDevSmbusBackend};
use crate::smbus::{parse_smbios_type17, SmbiosDimmInfo, SmbusBackend};
use crate::sysfs;

pub use crate::hwmon::{open_fan_controller, super_io_slots, HwmonCpuTemp as CpuTempReader};
use crate::superio::BoardInfo;

/// Where [`CpuTempReader`] and [`open_fan_controller`] get their values from.
pub const SENSOR_DRIVER: &str = "hwmon";

const SYS: &str = "/sys";
/// Device nodes belong to root unless a udev rule grants access.
const NO_ACCESS: &str = "No access to the device; install the zerorgb udev rules";

const EIO: i32 = 5;
const ENXIO: i32 = 6;
const ENODEV: i32 = 19;

pub fn default_gpu_i2c_backend() -> Arc<dyn I2cBackend> {
    Arc::new(I2cDevGpuBackend::new())
}

pub fn default_smbus_backend() -> Arc<dyn SmbusBackend> {
    Arc::new(I2cDevSmbusBackend::new())
}

/// Path of a HID interface as the rest of the app knows it. It doubles as the device id when there
/// is no serial number, but `/dev/hidraw<N>` is numbered in plug-in order, so USB devices are named
/// by their port.
pub(crate) fn hid_public_path(path: &str) -> String {
    sysfs::hidraw_usb_interface(Path::new(SYS), path)
        .map_or_else(|| path.to_owned(), |name| format!("usb:{name}"))
}

/// The reverse of [`hid_public_path`].
pub(crate) fn hid_system_path(path: &str) -> Result<String> {
    let Some(name) = path.strip_prefix("usb:") else {
        return Ok(path.to_owned());
    };
    sysfs::usb_interface_hidraw(Path::new(SYS), name).ok_or(Error::Disconnected)
}

fn is_unplugged(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(EIO | ENXIO | ENODEV))
}

/// The meaning of `error` for a HID device, where the system is more precise than its message.
pub(crate) fn map_hid_io_error(err: &hidapi::HidError, error: &std::io::Error) -> Option<Error> {
    if is_unplugged(error) {
        Some(Error::Disconnected)
    } else if error.kind() == std::io::ErrorKind::PermissionDenied {
        Some(Error::PermissionDenied(format!("{err}. {NO_ACCESS}")))
    } else {
        None
    }
}

/// The tty of an unplugged adapter keeps answering with an I/O error.
pub(crate) fn is_serial_unplugged(e: &std::io::Error) -> bool {
    is_unplugged(e)
}

/// What the user can do when the system refuses access to a USB device; `None` for other errors.
pub(crate) fn usb_denied_hint(e: &nusb::Error) -> Option<&'static str> {
    match e.kind() {
        nusb::ErrorKind::PermissionDenied => Some(NO_ACCESS),
        nusb::ErrorKind::Busy => {
            Some("Another program is probably using the device; close it and try again")
        }
        _ => None,
    }
}

/// Linux binds drivers per interface, so there is none for the whole device.
pub(crate) fn usb_driver(_dev: &nusb::DeviceInfo) -> Option<String> {
    None
}

/// Read populated DIMM slots without issuing any SMBus traffic, from the udev database, where
/// systemd (248+) publishes the SMBIOS memory entries for everyone. The kernel's own copy of the
/// table is readable by root only.
pub fn read_smbios_dimms() -> Vec<SmbiosDimmInfo> {
    if let Ok(table) = std::fs::read("/sys/firmware/dmi/tables/DMI") {
        return parse_smbios_type17(&table);
    }
    let dimms = std::fs::read_to_string("/run/udev/data/+dmi:id")
        .map(|data| parse_udev_dimms(&data))
        .unwrap_or_default();
    if dimms.is_empty() {
        tracing::debug!("no memory module info: SMBIOS needs root and udev has no copy of it");
    }
    dimms
}

/// Make and model of the motherboard; world-readable in sysfs.
pub fn read_board_info() -> BoardInfo {
    let read = |name: &str| {
        sysfs::read_attr(&Path::new("/sys/class/dmi/id").join(name)).unwrap_or_default()
    };
    BoardInfo {
        vendor: read("board_vendor"),
        product: read("board_name"),
        bios_version: read("bios_version"),
    }
}

/// Parse the `MEMORY_DEVICE_<n>_*` properties of a udev database entry.
fn parse_udev_dimms(data: &str) -> Vec<SmbiosDimmInfo> {
    let mut slots = std::collections::BTreeMap::<u32, SmbiosDimmInfo>::new();
    for line in data.lines() {
        let Some((slot, key, value)) = line
            .strip_prefix("E:MEMORY_DEVICE_")
            .and_then(|rest| rest.split_once('='))
            .and_then(|(name, value)| {
                let (slot, key) = name.split_once('_')?;
                Some((slot.parse().ok()?, key, value.trim()))
            })
        else {
            continue;
        };
        let dimm = slots.entry(slot).or_insert_with(|| SmbiosDimmInfo {
            device_locator: String::new(),
            bank_label: String::new(),
            manufacturer: String::new(),
            part_number: String::new(),
            serial_number: String::new(),
            memory_type: 0x02, // unknown
            speed_mts: 0,
            size_mb: 0,
        });
        match key {
            "LOCATOR" => value.clone_into(&mut dimm.device_locator),
            "BANK_LOCATOR" => value.clone_into(&mut dimm.bank_label),
            "MANUFACTURER" => value.clone_into(&mut dimm.manufacturer),
            "PART_NUMBER" => value.clone_into(&mut dimm.part_number),
            "SERIAL_NUMBER" => value.clone_into(&mut dimm.serial_number),
            "SPEED_MTS" => dimm.speed_mts = value.parse().unwrap_or(0),
            "SIZE" => dimm.size_mb = value.parse::<u64>().unwrap_or(0) / (1024 * 1024),
            "TYPE" => {
                dimm.memory_type = match value {
                    "DDR3" => 0x18,
                    "DDR4" => 0x1A,
                    "LPDDR4" => 0x1E,
                    "DDR5" => 0x22,
                    "LPDDR5" => 0x23,
                    _ => 0x02,
                }
            }
            _ => {}
        }
    }
    slots.into_values().filter(|d| d.size_mb > 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_os_codes() {
        let map = |code| {
            let error = || std::io::Error::from_raw_os_error(code);
            map_hid_io_error(&hidapi::HidError::IoError { error: error() }, &error())
        };
        assert!(matches!(map(ENODEV), Some(Error::Disconnected)));
        assert!(matches!(map(13), Some(Error::PermissionDenied(_)))); // EACCES
        assert!(map(32).is_none()); // EPIPE: stalled request
    }

    #[test]
    fn udev_entry_parses_populated_dimms() {
        // Shortened from a laptop with systemd 249; slot 1 made empty.
        let data = "I:1367636\n\
            E:MEMORY_ARRAY_LOCATION=System Board Or Motherboard\n\
            E:MEMORY_DEVICE_0_SIZE=4294967296\n\
            E:MEMORY_DEVICE_0_LOCATOR=ChannelA-DIMM0\n\
            E:MEMORY_DEVICE_0_BANK_LOCATOR=BANK 0\n\
            E:MEMORY_DEVICE_0_TYPE=DDR4\n\
            E:MEMORY_DEVICE_0_TYPE_DETAIL=Synchronous Unbuffered (Unregistered)\n\
            E:MEMORY_DEVICE_0_SPEED_MTS=2400\n\
            E:MEMORY_DEVICE_0_MANUFACTURER=Micron\n\
            E:MEMORY_DEVICE_0_PART_NUMBER=4ATF51264HZ-2G6E1\n\
            E:MEMORY_DEVICE_0_CONFIGURED_SPEED_MTS=2133\n\
            E:MEMORY_DEVICE_1_PRESENT=0\n\
            E:MEMORY_DEVICE_1_LOCATOR=ChannelB-DIMM0\n\
            E:MEMORY_ARRAY_NUM_DEVICES=2\n\
            V:1\n";
        let dimms = parse_udev_dimms(data);
        assert_eq!(dimms.len(), 1);
        assert_eq!(dimms[0].device_locator, "ChannelA-DIMM0");
        assert_eq!(dimms[0].bank_label, "BANK 0");
        assert_eq!(dimms[0].manufacturer, "Micron");
        assert_eq!(dimms[0].part_number, "4ATF51264HZ-2G6E1");
        assert_eq!(dimms[0].memory_type, 0x1A);
        assert_eq!(dimms[0].speed_mts, 2400);
        assert_eq!(dimms[0].size_mb, 4096);
    }
}
