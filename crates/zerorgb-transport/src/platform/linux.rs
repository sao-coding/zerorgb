use std::sync::Arc;

use zerorgb_core::transport::I2cBackend;
use zerorgb_core::Error;

use crate::smbus::{SmbiosDimmInfo, SmbusBackend};
use crate::{NvapiI2cBackend, PawnioSmbusBackend};

pub use crate::pawnio::{PawnioCpuTemp as CpuTempReader, PawnioMoboFans as MoboFansReader};

/// Where [`CpuTempReader`] and [`MoboFansReader`] get their values from.
pub const SENSOR_DRIVER: &str = "PawnIO";

pub fn default_gpu_i2c_backend() -> Arc<dyn I2cBackend> {
    Arc::new(NvapiI2cBackend::new())
}

pub fn default_smbus_backend() -> Arc<dyn SmbusBackend> {
    Arc::new(PawnioSmbusBackend::new())
}

/// The meaning of `error` for a HID device, where the system is more precise than its message.
pub(crate) fn map_hid_io_error(_err: &hidapi::HidError, error: &std::io::Error) -> Option<Error> {
    match error.raw_os_error()? {
        5    // EIO
        | 6  // ENXIO
        | 19 // ENODEV
            => Some(Error::Disconnected),
        _ => None,
    }
}

pub(crate) fn is_serial_unplugged(_e: &std::io::Error) -> bool {
    false
}

/// What the user can do when the system refuses access to a USB device; `None` for other errors.
pub(crate) fn usb_denied_hint(e: &nusb::Error) -> Option<&'static str> {
    matches!(
        e.kind(),
        nusb::ErrorKind::Busy | nusb::ErrorKind::PermissionDenied
    )
    .then_some("Another program is probably holding the device")
}

pub(crate) fn usb_driver(_dev: &nusb::DeviceInfo) -> Option<String> {
    None
}

pub fn read_smbios_dimms() -> Vec<SmbiosDimmInfo> {
    Vec::new()
}
