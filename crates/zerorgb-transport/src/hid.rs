use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use zerorgb_core::transport::{HidBackend, HidDevice, HidDeviceInfo};
use zerorgb_core::{Error, Result};

use crate::platform::{hid_public_path, hid_system_path, map_hid_io_error};

/// How long the first scan may take before the runtime starts without HID devices.
const INIT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a rescan may take before the last good list is returned instead.
const SCAN_TIMEOUT: Duration = Duration::from_secs(5);

/// Real devices through the `hidapi` crate (pure Rust backend: Win32 HID on Windows, hidraw on Linux).
///
/// Enumeration asks every HID device for its strings, and a device that stops answering
/// blocks that call indefinitely. Scans therefore run on their own thread: the caller waits a
/// bounded time and otherwise gets the last good list, and no new scan starts while a hung one
/// is still running.
pub struct HidApiBackend {
    shared: Arc<Shared>,
}

struct Shared {
    /// The first context that finished a scan; used only to open paths.
    opener: OnceLock<hidapi::HidApi>,
    /// The last list a scan returned.
    devices: Mutex<Vec<HidDeviceInfo>>,
    scanning: AtomicBool,
}

impl HidApiBackend {
    pub fn new() -> Result<Self> {
        let backend = Self {
            shared: Arc::new(Shared {
                opener: OnceLock::new(),
                devices: Mutex::new(Vec::new()),
                scanning: AtomicBool::new(false),
            }),
        };
        match backend.scan(INIT_TIMEOUT) {
            Some(Err(e)) => Err(e),
            Some(Ok(_)) => Ok(backend),
            None => {
                tracing::warn!(
                    "HID scan still running after {}s; starting without HID devices until it finishes",
                    INIT_TIMEOUT.as_secs()
                );
                Ok(backend)
            }
        }
    }

    /// Starts a scan unless one is running, and waits up to `timeout` for it.
    /// `None` means no result in time, or an earlier scan is still stuck.
    fn scan(&self, timeout: Duration) -> Option<Result<Vec<HidDeviceInfo>>> {
        if self.shared.scanning.swap(true, Ordering::AcqRel) {
            return None;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let shared = Arc::clone(&self.shared);
        let spawned = std::thread::Builder::new()
            .name("hid-scan".into())
            .spawn(move || {
                let result = scan_once(&shared);
                shared.scanning.store(false, Ordering::Release);
                let _ = tx.send(result);
            });
        if let Err(e) = spawned {
            self.shared.scanning.store(false, Ordering::Release);
            return Some(Err(Error::Transport(format!("cannot start HID scan: {e}"))));
        }
        rx.recv_timeout(timeout).ok()
    }
}

fn scan_once(shared: &Shared) -> Result<Vec<HidDeviceInfo>> {
    let api = hidapi::HidApi::new().map_err(|e| map_hid_error(&e))?;
    let list: Vec<HidDeviceInfo> = api
        .device_list()
        .map(|d| HidDeviceInfo {
            path: hid_public_path(&d.path().to_string_lossy()),
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            interface_number: d.interface_number(),
            serial_number: d.serial_number().map(str::to_owned),
            manufacturer: d.manufacturer_string().map(str::to_owned),
            product: d.product_string().map(str::to_owned),
        })
        .collect();
    *shared.devices.lock() = list.clone();
    // Keep the first context for opening paths; later ones are dropped with their lists.
    let _ = shared.opener.set(api);
    Ok(list)
}

impl HidBackend for HidApiBackend {
    fn name(&self) -> &'static str {
        "hidapi"
    }

    fn enumerate(&self) -> Result<Vec<HidDeviceInfo>> {
        if let Some(result) = self.scan(SCAN_TIMEOUT) {
            return result;
        }
        tracing::warn!("HID scan did not finish in time; using the previous device list");
        Ok(self.shared.devices.lock().clone())
    }

    fn open(&self, info: &HidDeviceInfo) -> Result<Box<dyn HidDevice>> {
        let path = CString::new(hid_system_path(&info.path)?)
            .map_err(|_| Error::InvalidArgument("device path contains a NUL byte".into()))?;
        let api = self
            .shared
            .opener
            .get()
            .ok_or_else(|| Error::Transport("HID scan has not finished yet".into()))?;
        let device = api.open_path(&path).map_err(|e| map_hid_error(&e))?;
        Ok(Box::new(HidApiDevice {
            device,
            info: info.clone(),
        }))
    }
}

/// An opened hidapi interface. hidapi's `HidDevice` is `Send` but its methods take `&self`,
/// so no extra locking is needed here.
struct HidApiDevice {
    device: hidapi::HidDevice,
    info: HidDeviceInfo,
}

impl HidDevice for HidApiDevice {
    fn info(&self) -> &HidDeviceInfo {
        &self.info
    }

    fn write(&mut self, data: &[u8]) -> Result<usize> {
        self.device.write(data).map_err(|e| map_hid_error(&e))
    }

    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        self.device
            .send_feature_report(data)
            .map_err(|e| map_hid_error(&e))
    }

    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.device
            .get_feature_report(buf)
            .map_err(|e| map_hid_error(&e))
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        self.device
            .read_timeout(buf, timeout_ms)
            .map_err(|e| map_hid_error(&e))
    }
}

/// Maps a hidapi error onto the shared error type. Checks OS error codes first so localized
/// messages (e.g. non-English Windows) still report `Error::Disconnected`, then falls back to
/// best-effort keyword matching.
fn map_hid_error(err: &hidapi::HidError) -> Error {
    let mapped = classify_hid_error(err);
    if matches!(mapped, Error::Disconnected) {
        tracing::info!("hid error treated as disconnect: {err:?}");
    }
    mapped
}

fn classify_hid_error(err: &hidapi::HidError) -> Error {
    if let hidapi::HidError::IoError { error } = err {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Error::Disconnected;
        }
        if let Some(mapped) = map_hid_io_error(err, error) {
            return mapped;
        }
    }
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    const GONE_HINTS: [&str; 4] = [
        "disconnect",
        "not connected",
        "no such device",
        "device not found",
    ];
    if GONE_HINTS.iter().any(|h| lower.contains(h)) {
        Error::Disconnected
    } else {
        Error::Transport(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_raw_os_disconnect_codes_map_regardless_of_locale() {
        for code in [1167, 433, 2] {
            let err = hidapi::HidError::IoError {
                error: std::io::Error::from_raw_os_error(code),
            };
            assert!(
                matches!(map_hid_error(&err), Error::Disconnected),
                "os error {code} ({err}) should map to Error::Disconnected"
            );
        }
        // ERROR_GEN_FAILURE (31): the device refused a request but is still attached.
        let busy = hidapi::HidError::IoError {
            error: std::io::Error::from_raw_os_error(31),
        };
        assert!(matches!(map_hid_error(&busy), Error::Transport(_)));
        // Non-disconnect OS error (ERROR_ACCESS_DENIED = 5) remains Transport.
        let denied = hidapi::HidError::IoError {
            error: std::io::Error::from_raw_os_error(5),
        };
        assert!(matches!(map_hid_error(&denied), Error::Transport(_)));
    }

    #[test]
    fn non_english_io_error_and_english_fallback_mapping() {
        let localized_not_found = hidapi::HidError::IoError {
            error: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "裝置未連線。 (os error 1167)",
            ),
        };
        assert!(matches!(
            map_hid_error(&localized_not_found),
            Error::Disconnected
        ));

        let localized_other = hidapi::HidError::IoError {
            error: std::io::Error::other("資料傳輸逾時"),
        };
        assert!(matches!(
            map_hid_error(&localized_other),
            Error::Transport(_)
        ));

        let hint = hidapi::HidError::HidApiError {
            message: "The device is not connected.".into(),
        };
        assert!(matches!(map_hid_error(&hint), Error::Disconnected));
    }
}
