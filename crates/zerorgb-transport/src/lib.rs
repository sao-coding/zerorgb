//! Transport backends: HID (hidapi, virtual), USB bulk (nusb, virtual), I2C (NvAPI or `i2c-dev`,
//! virtual), USB-serial (serialport, virtual) and SMBus (PawnIO or `i2c-dev`, virtual).

pub mod composite;
pub mod cpu_temp;
pub mod hid;
#[cfg(target_os = "linux")]
pub mod hwmon;
pub mod i2c;
#[cfg(target_os = "linux")]
pub mod i2c_dev;
#[cfg(windows)]
pub mod pawnio;
mod platform;
pub mod serial;
pub mod smbus;
pub mod superio;
#[cfg(target_os = "linux")]
mod sysfs;
pub mod usb;
pub mod virtual_dev;
pub mod virtual_serial;
pub mod virtual_usb;

pub use composite::{CompositeBackend, CompositeUsbBackend};
pub use hid::HidApiBackend;
pub use i2c::{I2cSlave, I2cTransfer, NvapiI2cBackend, VirtualI2cBackend, VirtualI2cHandle};
pub use platform::{
    default_gpu_i2c_backend, default_smbus_backend, open_fan_controller, read_board_info,
    read_smbios_dimms, super_io_slots, CpuTempReader, SENSOR_DRIVER,
};
pub use serial::SerialPortBackend;
pub use smbus::{
    check_smbus_addr, parse_smbios_type17, SmbiosDimmInfo, SmbusBackend, SmbusBus, SmbusBusInfo,
    SmbusSlave, SmbusTransfer, VirtualSmbusBackend, VirtualSmbusBus, SMBUS_BLOCK_MAX,
};
pub use superio::{BoardInfo, FanController, FanOutput, SlotReport};
pub use usb::NusbBackend;
pub use virtual_dev::{VirtualBackend, VirtualDeviceSpec, VirtualHandle};
pub use virtual_serial::{VirtualSerialBackend, VirtualSerialHandle};
pub use virtual_usb::{VirtualUsbBackend, VirtualUsbHandle, VirtualUsbSpec};
