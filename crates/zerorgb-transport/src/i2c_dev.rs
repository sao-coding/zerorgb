//! Linux I2C through `/dev/i2c-*` (the `i2c-dev` kernel module): the chipset SMBus for DRAM
//! lighting and the I2C buses of NVIDIA GPUs. Needs read/write access to those nodes (see
//! `packaging/linux/60-zerorgb.rules`). The kernel serialises transactions per adapter.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use i2cdev::core::I2CDevice as _;
use i2cdev::linux::{LinuxI2CDevice, LinuxI2CError};
use parking_lot::Mutex;
use zerorgb_core::transport::{I2cBackend, I2cBusInfo, I2cDevice};
use zerorgb_core::{Error, Result};

use crate::smbus::{
    check_smbus_addr, SmbusBackend, SmbusBus, SmbusBusInfo, SMBUS_BLOCK_MAX, SPD_ADDR_MAX,
    SPD_ADDR_MIN,
};
use crate::sysfs::{self, Adapter};

const I2C_DEVICES: &str = "/sys/bus/i2c/devices";
const PCI_VENDOR_NVIDIA: u16 = 0x10DE;

fn node(number: u32) -> String {
    format!("/dev/i2c-{number}")
}

fn map_err(e: LinuxI2CError, what: &str) -> Error {
    let e = std::io::Error::from(e);
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => Error::PermissionDenied(format!("{what}: {e}")),
        std::io::ErrorKind::NotFound => {
            Error::NotFound(format!("{what}: {e} (is the i2c-dev module loaded?)"))
        }
        _ => Error::Transport(format!("{what}: {e}")),
    }
}

/// Opens `address` on an adapter without sending anything. Fails with "busy" when a kernel
/// driver owns the address, so a device the kernel manages is never disturbed.
fn open_slave(number: u32, address: u8) -> Result<LinuxI2CDevice> {
    let path = node(number);
    LinuxI2CDevice::new(&path, u16::from(address)).map_err(|e| map_err(e, &path))
}

// ---------------------------------------------------------------------------------------------
// Chipset SMBus (DRAM)
// ---------------------------------------------------------------------------------------------

/// Chipset SMBus controllers that DRAM modules sit on.
#[derive(Default)]
pub struct I2cDevSmbusBackend {
    buses: Mutex<Vec<Arc<I2cDevSmbus>>>,
}

impl I2cDevSmbusBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

fn smbus_info(a: &Adapter) -> Option<SmbusBusInfo> {
    let port = sysfs::number_after(&a.name, "port ").unwrap_or(0);
    let piix4 = a.name.contains("PIIX4");
    let info = SmbusBusInfo {
        path: format!("i2c-dev:{}:{port}", a.pci.slot),
        adapter: "i2c-dev".into(),
        controller: if piix4 { "PIIX4" } else { "i801" }.into(),
        port,
        io_base: 0,
        vendor_id: a.pci.vendor,
        product_id: a.pci.device,
        subsystem_vendor_id: a.pci.subsys_vendor,
        subsystem_product_id: a.pci.subsys_device,
        name: a.name.clone(),
    };
    // AMD: DIMMs are on port 0 or the auxiliary port 1; ports 2..4 are for other board devices.
    (info.is_dram_smbus() && !(piix4 && port > 1)).then_some(info)
}

impl SmbusBackend for I2cDevSmbusBackend {
    fn name(&self) -> &'static str {
        "i2c-dev-smbus"
    }

    fn enumerate(&self) -> Result<Vec<Arc<dyn SmbusBus>>> {
        let mut found = Vec::new();
        let mut failure = None;
        for adapter in sysfs::i2c_adapters(Path::new(I2C_DEVICES)) {
            let Some(info) = smbus_info(&adapter) else {
                continue;
            };
            // Only checks access to the node; nothing is sent.
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(node(adapter.number))
            {
                Ok(_) => found.push(Arc::new(I2cDevSmbus {
                    info,
                    number: adapter.number,
                    open: Mutex::new(None),
                    tx: AtomicU64::new(0),
                })),
                Err(e) => failure = Some(map_err(e.into(), &node(adapter.number))),
            }
        }
        if let (true, Some(e)) = (found.is_empty(), failure) {
            return Err(e);
        }
        self.buses.lock().clone_from(&found);
        Ok(found.into_iter().map(|b| b as Arc<dyn SmbusBus>).collect())
    }

    fn release(&self) {
        for b in self.buses.lock().iter() {
            *b.open.lock() = None;
        }
    }
}

struct I2cDevSmbus {
    info: SmbusBusInfo,
    number: u32,
    /// The slave used last; reopened when the address changes.
    open: Mutex<Option<(u8, LinuxI2CDevice)>>,
    tx: AtomicU64,
}

impl I2cDevSmbus {
    fn with<R>(
        &self,
        addr: u8,
        is_write: bool,
        f: impl FnOnce(&mut LinuxI2CDevice) -> std::result::Result<R, LinuxI2CError>,
    ) -> Result<R> {
        check_smbus_addr(addr, is_write)?;
        let mut open = self.open.lock();
        if open.as_ref().is_none_or(|(a, _)| *a != addr) {
            *open = None;
            *open = Some((addr, self.open_addr(addr)?));
        }
        let (_, dev) = open.as_mut().expect("opened above");
        self.tx.fetch_add(1, Ordering::Relaxed);
        f(dev).map_err(|e| map_err(e, &format!("{} 0x{addr:02X}", self.info.path)))
    }

    fn open_addr(&self, addr: u8) -> Result<LinuxI2CDevice> {
        if (SPD_ADDR_MIN..=SPD_ADDR_MAX).contains(&addr) {
            // The kernel's spd5118 / ee1004 driver usually owns the SPD addresses. RAM detection
            // must still see them: they tell it which addresses are DDR5 PMICs to stay away from.
            let path = node(self.number);
            // SAFETY: sharing the address with the kernel driver is sound because only single,
            // atomic reads are ever issued: `check_smbus_addr` refuses every write to this range.
            return unsafe { LinuxI2CDevice::force_new(&path, u16::from(addr)) }
                .map_err(|e| map_err(e, &path));
        }
        open_slave(self.number, addr)
    }
}

impl SmbusBus for I2cDevSmbus {
    fn info(&self) -> &SmbusBusInfo {
        &self.info
    }
    fn write_quick(&self, addr: u8, read_write: bool) -> Result<()> {
        // Counts as a write either way, like the PawnIO backend: a quick command can toggle the
        // write protection of an SPD EEPROM.
        self.with(addr, true, |d| d.smbus_write_quick(read_write))
    }
    fn read_byte(&self, addr: u8) -> Result<u8> {
        self.with(addr, false, i2cdev::core::I2CDevice::smbus_read_byte)
    }
    fn write_byte(&self, addr: u8, val: u8) -> Result<()> {
        self.with(addr, true, |d| d.smbus_write_byte(val))
    }
    fn read_byte_data(&self, addr: u8, cmd: u8) -> Result<u8> {
        self.with(addr, false, |d| d.smbus_read_byte_data(cmd))
    }
    fn write_byte_data(&self, addr: u8, cmd: u8, val: u8) -> Result<()> {
        self.with(addr, true, |d| d.smbus_write_byte_data(cmd, val))
    }
    fn read_word_data(&self, addr: u8, cmd: u8) -> Result<u16> {
        self.with(addr, false, |d| d.smbus_read_word_data(cmd))
    }
    fn write_word_data(&self, addr: u8, cmd: u8, val: u16) -> Result<()> {
        self.with(addr, true, |d| d.smbus_write_word_data(cmd, val))
    }
    fn read_block_data(&self, addr: u8, cmd: u8) -> Result<Vec<u8>> {
        self.with(addr, false, |d| d.smbus_read_block_data(cmd))
    }
    fn write_block_data(&self, addr: u8, cmd: u8, data: &[u8]) -> Result<()> {
        if data.is_empty() || data.len() > SMBUS_BLOCK_MAX {
            return Err(Error::InvalidArgument(format!(
                "SMBus block of {} bytes (1..={SMBUS_BLOCK_MAX} allowed)",
                data.len()
            )));
        }
        self.with(addr, true, |d| d.smbus_write_block_data(cmd, data))
    }
    fn tx_count(&self) -> u64 {
        self.tx.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------------------------------------
// NVIDIA GPU I2C
// ---------------------------------------------------------------------------------------------

/// I2C buses of NVIDIA GPUs with the proprietary driver, which registers one adapter per port.
/// Like the NvAPI backend, only port [`zerorgb_nvapi_i2c::RGB_PORT`] is listed: the others carry
/// voltage regulators.
#[derive(Default)]
pub struct I2cDevGpuBackend {
    /// Bus path -> current `i2c-N` number.
    adapters: Mutex<HashMap<String, u32>>,
}

impl I2cDevGpuBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl I2cBackend for I2cDevGpuBackend {
    fn name(&self) -> &'static str {
        "i2c-dev-gpu"
    }

    fn enumerate(&self) -> Result<Vec<I2cBusInfo>> {
        let mut known = self.adapters.lock();
        known.clear();
        let mut out = Vec::new();
        for a in sysfs::i2c_adapters(Path::new(I2C_DEVICES)) {
            let port = sysfs::number_after(&a.name, "NVIDIA i2c adapter ");
            if a.pci.vendor != PCI_VENDOR_NVIDIA || port != Some(zerorgb_nvapi_i2c::RGB_PORT) {
                continue;
            }
            let port = zerorgb_nvapi_i2c::RGB_PORT;
            let path = format!("i2c-dev:{}:port{port}", a.pci.slot);
            known.insert(path.clone(), a.number);
            out.push(I2cBusInfo {
                path,
                adapter: "i2c-dev".into(),
                port,
                vendor_id: a.pci.vendor,
                product_id: a.pci.device,
                subsystem_vendor_id: a.pci.subsys_vendor,
                subsystem_product_id: a.pci.subsys_device,
                product: None,
            });
        }
        Ok(out)
    }

    fn open(&self, info: &I2cBusInfo, address: u8) -> Result<Box<dyn I2cDevice>> {
        if address > 0x7F {
            return Err(Error::InvalidArgument(format!(
                "I2C address 0x{address:02X} is not 7-bit"
            )));
        }
        let number = self
            .adapters
            .lock()
            .get(&info.path)
            .copied()
            .ok_or_else(|| Error::NotFound(info.path.clone()))?;
        Ok(Box::new(I2cDevGpuDevice {
            dev: open_slave(number, address)?,
            info: info.clone(),
            address,
        }))
    }
}

struct I2cDevGpuDevice {
    dev: LinuxI2CDevice,
    info: I2cBusInfo,
    address: u8,
}

impl I2cDevice for I2cDevGpuDevice {
    fn info(&self) -> &I2cBusInfo {
        &self.info
    }

    fn address(&self) -> u8 {
        self.address
    }

    // Each transfer goes out as the SMBus operation with the same bytes on the wire, which is
    // what the NVIDIA driver implements best; only shapes without one use a plain I2C write.
    fn write(&mut self, reg: Option<u8>, data: &[u8]) -> Result<()> {
        let d = &mut self.dev;
        match (reg, data) {
            (None, [b]) => d.smbus_write_byte(*b),
            (Some(r), []) => d.smbus_write_byte(r),
            (Some(r), [b]) => d.smbus_write_byte_data(r, *b),
            (Some(r), [lo, hi]) => d.smbus_write_word_data(r, u16::from_le_bytes([*lo, *hi])),
            (Some(r), [len, payload @ ..])
                if usize::from(*len) == payload.len() && payload.len() <= SMBUS_BLOCK_MAX =>
            {
                d.smbus_write_block_data(r, payload)
            }
            (Some(r), _) => d.write(&[&[r], data].concat()),
            (None, _) => d.write(data),
        }
        .map_err(|e| map_err(e, &self.info.path))
    }

    fn read(&mut self, reg: Option<u8>, buf: &mut [u8]) -> Result<()> {
        let d = &mut self.dev;
        let len = buf.len();
        let data = match (reg, len) {
            (_, 0) => return Ok(()),
            (None, 1) => d.smbus_read_byte().map(|b| vec![b]),
            (None, _) => {
                let mut tmp = vec![0u8; len];
                d.read(&mut tmp).map(|()| tmp)
            }
            (Some(r), 1) => d.smbus_read_byte_data(r).map(|b| vec![b]),
            (Some(r), 2) => d.smbus_read_word_data(r).map(|w| w.to_le_bytes().to_vec()),
            (Some(r), 3..=SMBUS_BLOCK_MAX) => d.smbus_read_i2c_block_data(r, len as u8),
            (Some(_), _) => {
                return Err(Error::InvalidArgument(format!(
                    "I2C register read of {len} bytes (at most {SMBUS_BLOCK_MAX})"
                )))
            }
        }
        .map_err(|e| map_err(e, &self.info.path))?;
        if data.len() != len {
            return Err(Error::Transport(format!(
                "{}: short read ({} of {len} bytes)",
                self.info.path,
                data.len()
            )));
        }
        buf.copy_from_slice(&data);
        Ok(())
    }
}
