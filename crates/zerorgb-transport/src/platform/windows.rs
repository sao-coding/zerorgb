use std::sync::Arc;

use zerorgb_core::transport::I2cBackend;
use zerorgb_core::{Error, Result};

use crate::smbus::{parse_smbios_board, parse_smbios_type17, SmbiosDimmInfo, SmbusBackend};
use crate::superio::BoardInfo;
use crate::NvapiI2cBackend;

use crate::pawnio::PawnioSmbusBackend;
pub use crate::pawnio::{open_fan_controller, super_io_slots, PawnioCpuTemp as CpuTempReader};

/// Where [`CpuTempReader`] and [`open_fan_controller`] get their values from.
pub const SENSOR_DRIVER: &str = "PawnIO";

pub fn default_gpu_i2c_backend() -> Arc<dyn I2cBackend> {
    Arc::new(NvapiI2cBackend::new())
}

pub fn default_smbus_backend() -> Arc<dyn SmbusBackend> {
    Arc::new(PawnioSmbusBackend::new())
}

/// Path of a HID interface as the rest of the app knows it.
pub(crate) fn hid_public_path(path: &str) -> String {
    path.to_owned()
}

/// The reverse of [`hid_public_path`].
#[allow(clippy::unnecessary_wraps, reason = "the device can be gone on Linux")]
pub(crate) fn hid_system_path(path: &str) -> Result<String> {
    Ok(path.to_owned())
}

/// The meaning of `error` for a HID device, where the system is more precise than its message.
/// Works for any display language of Windows.
pub(crate) fn map_hid_io_error(err: &hidapi::HidError, error: &std::io::Error) -> Option<Error> {
    match error.raw_os_error()? {
        // ERROR_GEN_FAILURE ("a device attached to the system is not functioning"): the device
        // refused or stalled one request (e.g. a keyboard busy writing its flash). It is still
        // attached, so this is a failed transfer, not a disconnect.
        31 => Some(Error::Transport(err.to_string())),
        2      // ERROR_FILE_NOT_FOUND
        | 433  // ERROR_NO_SUCH_DEVICE
        | 1167 // ERROR_DEVICE_NOT_CONNECTED
            => Some(Error::Disconnected),
        _ => None,
    }
}

/// Windows reports an unplugged serial adapter as one of these instead of a typed error.
pub(crate) fn is_serial_unplugged(e: &std::io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(
            2      // ERROR_FILE_NOT_FOUND
            | 22   // ERROR_BAD_COMMAND
            | 55   // ERROR_DEV_NOT_EXIST
            | 433  // ERROR_NO_SUCH_DEVICE
            | 1167 // ERROR_DEVICE_NOT_CONNECTED
        )
    )
}

/// What the user can do when the system refuses access to a USB device; `None` for other errors.
pub(crate) fn usb_denied_hint(e: &nusb::Error) -> Option<&'static str> {
    /// "Somebody else holds this device".
    const BUSY_CODES: [u32; 4] = [
        5,    // ERROR_ACCESS_DENIED
        32,   // ERROR_SHARING_VIOLATION
        170,  // ERROR_BUSY
        2404, // ERROR_DEVICE_IN_USE
    ];
    let held_elsewhere = matches!(
        e.kind(),
        nusb::ErrorKind::Busy | nusb::ErrorKind::PermissionDenied
    ) || e.os_error().is_some_and(|c| BUSY_CODES.contains(&c));
    held_elsewhere.then_some(
        "Another program is probably holding the device; close vendor software such as L-Connect \
         and try again",
    )
}

/// Driver bound to the whole device.
pub(crate) fn usb_driver(dev: &nusb::DeviceInfo) -> Option<String> {
    dev.driver().map(str::to_owned)
}

/// Read populated DIMM slots from the OS SMBIOS table without issuing any SMBus traffic.
pub fn read_smbios_dimms() -> Vec<SmbiosDimmInfo> {
    parse_smbios_type17(&read_smbios_table())
}

/// Make and model of the motherboard.
pub fn read_board_info() -> BoardInfo {
    parse_smbios_board(&read_smbios_table())
}

/// The SMBIOS structures without the header Windows puts in front; empty if unavailable.
fn read_smbios_table() -> Vec<u8> {
    use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");

    let needed = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if needed <= 8 {
        return Vec::new();
    }
    let mut buf = vec![0u8; needed as usize];
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr(), needed) };
    if got <= 8 {
        return Vec::new();
    }
    buf.truncate(got as usize);
    // RawSMBIOSData header: Used20CallingMethod(1), Major(1), Minor(1), DmiRevision(1), Length(4)
    let table_len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let table = buf.get(8..8 + table_len).unwrap_or(&buf[8..]);
    table.to_vec()
}
