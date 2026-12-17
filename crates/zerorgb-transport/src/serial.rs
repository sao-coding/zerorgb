//! USB-serial ports (virtual COM ports of CH340 / FTDI / CP210x adapters) through the
//! `serialport` crate. Enumeration only lists ports that report a USB vid/pid and never opens
//! them; a port is opened only when a plugin matched it.

use std::io::{Read, Write};
use std::time::Duration;

use zerorgb_core::transport::{SerialBackend, SerialDevice, SerialPortInfo, SerialSettings};
use zerorgb_core::{Error, Result};

/// Real ports.
#[derive(Default)]
pub struct SerialPortBackend;

impl SerialPortBackend {
    pub fn new() -> Self {
        Self
    }
}

impl SerialBackend for SerialPortBackend {
    fn name(&self) -> &'static str {
        "serialport"
    }

    fn enumerate(&self) -> Result<Vec<SerialPortInfo>> {
        let ports = serialport::available_ports().map_err(|e| map_serial_error(&e))?;
        Ok(ports
            .into_iter()
            .filter_map(|p| match p.port_type {
                serialport::SerialPortType::UsbPort(u) => Some(SerialPortInfo {
                    path: p.port_name,
                    vendor_id: u.vid,
                    product_id: u.pid,
                    serial_number: u.serial_number.filter(|s| !s.is_empty()),
                    manufacturer: u.manufacturer,
                    product: u.product,
                }),
                _ => None,
            })
            .collect())
    }

    fn open(
        &self,
        info: &SerialPortInfo,
        settings: SerialSettings,
    ) -> Result<Box<dyn SerialDevice>> {
        let timeout = Duration::from_millis(u64::from(settings.timeout_ms));
        let port = serialport::new(&info.path, settings.baud_rate)
            .data_bits(serialport::DataBits::Eight)
            .parity(serialport::Parity::None)
            .stop_bits(serialport::StopBits::One)
            .flow_control(serialport::FlowControl::None)
            .timeout(timeout)
            .open()
            .map_err(|e| map_serial_error(&e))?;
        Ok(Box::new(SerialPortDevice {
            port,
            info: info.clone(),
        }))
    }
}

struct SerialPortDevice {
    port: Box<dyn serialport::SerialPort>,
    info: SerialPortInfo,
}

impl SerialDevice for SerialPortDevice {
    fn info(&self) -> &SerialPortInfo {
        &self.info
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        self.port.write_all(data).map_err(|e| map_io_error(&e))
    }

    fn read(&mut self, buf: &mut [u8], timeout_ms: u32) -> Result<usize> {
        self.port
            .set_timeout(Duration::from_millis(u64::from(timeout_ms)))
            .map_err(|e| map_serial_error(&e))?;
        match self.port.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(map_io_error(&e)),
        }
    }

    fn clear_input(&mut self) -> Result<()> {
        self.port
            .clear(serialport::ClearBuffer::Input)
            .map_err(|e| map_serial_error(&e))
    }
}

fn map_serial_error(e: &serialport::Error) -> Error {
    match e.kind {
        serialport::ErrorKind::NoDevice => Error::Disconnected,
        serialport::ErrorKind::Io(kind) => map_io_kind(kind, &e.description),
        serialport::ErrorKind::InvalidInput => Error::InvalidArgument(e.description.clone()),
        serialport::ErrorKind::Unknown => Error::Transport(e.description.clone()),
    }
}

fn map_io_kind(kind: std::io::ErrorKind, msg: &str) -> Error {
    match kind {
        std::io::ErrorKind::NotFound
        | std::io::ErrorKind::BrokenPipe
        | std::io::ErrorKind::UnexpectedEof => Error::Disconnected,
        std::io::ErrorKind::PermissionDenied => Error::PermissionDenied(msg.to_owned()),
        _ => Error::Transport(msg.to_owned()),
    }
}

fn map_io_error(e: &std::io::Error) -> Error {
    // Windows reports an unplugged adapter as one of these instead of a typed error.
    #[cfg(windows)]
    if matches!(
        e.raw_os_error(),
        Some(
            2      // ERROR_FILE_NOT_FOUND
            | 22   // ERROR_BAD_COMMAND
            | 55   // ERROR_DEV_NOT_EXIST
            | 433  // ERROR_NO_SUCH_DEVICE
            | 1167 // ERROR_DEVICE_NOT_CONNECTED
        )
    ) {
        return Error::Disconnected;
    }
    match e.kind() {
        // Opening a port someone else holds: do not treat IO-time denial as a disconnect.
        std::io::ErrorKind::PermissionDenied => Error::Transport(e.to_string()),
        kind => map_io_kind(kind, &e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_map_to_disconnect_or_transport() {
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert!(matches!(map_io_error(&gone), Error::Disconnected));
        let other = std::io::Error::other("boom");
        assert!(matches!(map_io_error(&other), Error::Transport(_)));
        let denied = serialport::Error::new(
            serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied),
            "Access is denied.",
        );
        assert!(matches!(
            map_serial_error(&denied),
            Error::PermissionDenied(_)
        ));
        let nodev = serialport::Error::new(serialport::ErrorKind::NoDevice, "gone");
        assert!(matches!(map_serial_error(&nodev), Error::Disconnected));
    }

    #[cfg(windows)]
    #[test]
    fn windows_unplug_codes_map_to_disconnect() {
        for code in [2, 22, 55, 433, 1167] {
            let e = std::io::Error::from_raw_os_error(code);
            assert!(matches!(map_io_error(&e), Error::Disconnected), "{code}");
        }
    }
}
