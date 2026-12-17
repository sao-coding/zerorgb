//! Scriptable in-memory serial ports for tests and the `plugin_run` harness.
//!
//! A virtual port records every write, serves queued input, and can react to writes with
//! *response rules*: "when a write starts with prefix P, queue bytes R as input". Opening is
//! exclusive: a second `open` fails with `PermissionDenied` until the first handle is dropped.

use std::collections::VecDeque;
use std::sync::Arc;

use parking_lot::Mutex;
use zerorgb_core::transport::{SerialBackend, SerialDevice, SerialPortInfo, SerialSettings};
use zerorgb_core::{Error, Result};

#[derive(Debug, Clone)]
struct ResponseRule {
    prefix: Vec<u8>,
    response: Vec<u8>,
}

struct PortState {
    info: SerialPortInfo,
    connected: bool,
    claimed: bool,
    /// Settings of the last successful open.
    opened_with: Option<SerialSettings>,
    writes: Vec<Vec<u8>>,
    input: VecDeque<u8>,
    rules: Vec<ResponseRule>,
}

type SharedPort = Arc<Mutex<PortState>>;

/// Inspect / drive a virtual port from tests.
#[derive(Clone)]
pub struct VirtualSerialHandle {
    state: SharedPort,
}

impl VirtualSerialHandle {
    /// All writes in order.
    pub fn writes(&self) -> Vec<Vec<u8>> {
        self.state.lock().writes.clone()
    }

    /// Queue bytes the plugin can read.
    pub fn push_input(&self, data: &[u8]) {
        self.state.lock().input.extend(data);
    }

    /// When a write starts with `prefix`, queue `response` as input. Every matching rule fires.
    pub fn respond_to(&self, prefix: &[u8], response: &[u8]) {
        self.state.lock().rules.push(ResponseRule {
            prefix: prefix.to_vec(),
            response: response.to_vec(),
        });
    }

    /// Settings the port was last opened with.
    pub fn opened_with(&self) -> Option<SerialSettings> {
        self.state.lock().opened_with
    }

    /// Is a handle currently open?
    pub fn is_open(&self) -> bool {
        self.state.lock().claimed
    }

    /// Remove the port (enumerate no longer lists it; IO on open handles returns Disconnected).
    pub fn unplug(&self) {
        self.state.lock().connected = false;
    }
}

#[derive(Default)]
pub struct VirtualSerialBackend {
    ports: Mutex<Vec<SharedPort>>,
}

impl VirtualSerialBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a port with path `"virtual-serial:<name>"`. A port with the same path replaces
    /// (and unplugs) the old one.
    pub fn add_port(&self, name: &str, vendor_id: u16, product_id: u16) -> VirtualSerialHandle {
        let info = SerialPortInfo {
            path: format!("virtual-serial:{name}"),
            vendor_id,
            product_id,
            serial_number: None,
            manufacturer: Some("zerorgb".to_owned()),
            product: Some(name.to_owned()),
        };
        let state = Arc::new(Mutex::new(PortState {
            info: info.clone(),
            connected: true,
            claimed: false,
            opened_with: None,
            writes: Vec::new(),
            input: VecDeque::new(),
            rules: Vec::new(),
        }));
        let mut ports = self.ports.lock();
        ports.retain(|p| {
            let mut p = p.lock();
            if p.info.path == info.path {
                p.connected = false;
                false
            } else {
                true
            }
        });
        ports.push(Arc::clone(&state));
        VirtualSerialHandle { state }
    }
}

impl SerialBackend for VirtualSerialBackend {
    fn name(&self) -> &'static str {
        "virtual-serial"
    }

    fn enumerate(&self) -> Result<Vec<SerialPortInfo>> {
        Ok(self
            .ports
            .lock()
            .iter()
            .map(|p| p.lock())
            .filter(|p| p.connected)
            .map(|p| p.info.clone())
            .collect())
    }

    fn open(
        &self,
        info: &SerialPortInfo,
        settings: SerialSettings,
    ) -> Result<Box<dyn SerialDevice>> {
        let state = self
            .ports
            .lock()
            .iter()
            .find(|p| p.lock().info.path == info.path)
            .cloned()
            .ok_or_else(|| Error::NotFound(info.path.clone()))?;
        {
            let mut s = state.lock();
            if !s.connected {
                return Err(Error::NotFound(info.path.clone()));
            }
            if s.claimed {
                return Err(Error::PermissionDenied(format!("{} is in use", info.path)));
            }
            s.claimed = true;
            s.opened_with = Some(settings);
        }
        Ok(Box::new(VirtualSerialDevice {
            state,
            info: info.clone(),
        }))
    }
}

struct VirtualSerialDevice {
    state: SharedPort,
    info: SerialPortInfo,
}

impl Drop for VirtualSerialDevice {
    fn drop(&mut self) {
        self.state.lock().claimed = false;
    }
}

impl SerialDevice for VirtualSerialDevice {
    fn info(&self) -> &SerialPortInfo {
        &self.info
    }

    fn write(&mut self, data: &[u8]) -> Result<()> {
        let mut s = self.state.lock();
        if !s.connected {
            return Err(Error::Disconnected);
        }
        s.writes.push(data.to_vec());
        let replies: Vec<Vec<u8>> = s
            .rules
            .iter()
            .filter(|r| data.starts_with(&r.prefix))
            .map(|r| r.response.clone())
            .collect();
        for r in replies {
            s.input.extend(r);
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], _timeout_ms: u32) -> Result<usize> {
        let mut s = self.state.lock();
        if !s.connected {
            return Err(Error::Disconnected);
        }
        let n = buf.len().min(s.input.len());
        for b in buf.iter_mut().take(n) {
            *b = s.input.pop_front().unwrap_or(0);
        }
        Ok(n)
    }

    fn clear_input(&mut self) -> Result<()> {
        let mut s = self.state.lock();
        if !s.connected {
            return Err(Error::Disconnected);
        }
        s.input.clear();
        Ok(())
    }
}
