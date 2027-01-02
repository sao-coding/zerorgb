//! SMBus transport contract, SPD safety guards, SMBIOS Type 17 memory info, and a virtual
//! SMBus backend for unit tests.

use std::collections::HashMap;
use std::sync::Arc;

use crate::superio::BoardInfo;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use zerorgb_core::{Error, Result};

/// Maximum SMBus block payload length (SMBus 2.0 specification).
pub const SMBUS_BLOCK_MAX: usize = 32;

/// First and last 7-bit SPD EEPROM addresses (`0x50..=0x57`).
pub const SPD_ADDR_MIN: u8 = 0x50;
pub const SPD_ADDR_MAX: u8 = 0x57;

/// DDR4 SPD page-select broadcast addresses (`0x36` = page 0, `0x37` = page 1).
pub const DDR4_PAGE_ADDR_MIN: u8 = 0x36;
pub const DDR4_PAGE_ADDR_MAX: u8 = 0x37;

/// Address known to lock up SMBus controllers on some motherboards (e.g. ASRock B760 PRO RS,
/// OpenRGB MR !2548).
pub const UNSAFE_PROBE_ADDR: u8 = 0x7E;

/// Enforce hard safety invariants before any SMBus transaction reaches hardware or virtual bus:
/// - 7-bit address (`<= 0x7F`)
/// - Never write to SPD EEPROM (`0x50..=0x57`) or DDR4 SPD page-select (`0x36..=0x37`)
/// - Never touch `0x7E`
pub fn check_smbus_addr(addr: u8, is_write: bool) -> Result<()> {
    if addr > 0x7F {
        return Err(Error::InvalidArgument(format!(
            "SMBus address 0x{addr:02X} is not 7-bit"
        )));
    }
    if addr == UNSAFE_PROBE_ADDR {
        return Err(Error::InvalidArgument(
            "refusing SMBus access to 0x7E (unsafe probe address)".into(),
        ));
    }
    if is_write
        && ((SPD_ADDR_MIN..=SPD_ADDR_MAX).contains(&addr)
            || (DDR4_PAGE_ADDR_MIN..=DDR4_PAGE_ADDR_MAX).contains(&addr))
    {
        return Err(Error::InvalidArgument(format!(
            "refusing SMBus write to SPD EEPROM / page address 0x{addr:02X}"
        )));
    }
    Ok(())
}

/// Metadata describing one enumerated SMBus host controller / port.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SmbusBusInfo {
    /// Unique backend path, e.g. `"pawnio:piix4_0"` or `"virtual-smbus:dram0"`.
    pub path: String,
    /// Backend adapter name, e.g. `"pawnio"` or `"virtual"`.
    pub adapter: String,
    /// Controller kind reported by module, e.g. `"PIIX4"`, `"i801"`, `"NCT6793"`, `"IntelIMC"`.
    pub controller: String,
    /// Logical port / bus index on the controller.
    pub port: u8,
    /// Controller I/O base address (if applicable).
    pub io_base: u16,
    pub vendor_id: u16,
    pub product_id: u16,
    pub subsystem_vendor_id: u16,
    pub subsystem_product_id: u16,
    pub name: String,
}

impl SmbusBusInfo {
    /// Matches OpenRGB's `IF_DRAM_SMBUS(pci_vendor, pci_device)` whitelist (`pci_ids.h`).
    pub fn is_dram_smbus(&self) -> bool {
        match (self.vendor_id, self.product_id) {
            (0x1022, 0x790B) => true, // AMD FCH SMBus
            (
                0x8086,
                0x3A30 // ICH10
                | 0xA123 // Sunrise Point-H
                | 0x2085 // Skylake-X PCU
                | 0xA2A3 // Kaby Lake-H
                | 0xA323 // Cannon Lake-H
                | 0x06A3 // Comet Lake-H
                | 0xA3A3 // Comet Lake-V
                | 0x43A3 // Tiger Lake
                | 0x7AA3 // Alder Lake
                | 0x7A23 // Raptor Lake
                | 0x7F23, // Arrow Lake
            ) => true,
            _ => false,
        }
    }
}

/// An opened SMBus host controller bus capable of addressing 7-bit slaves on that bus.
pub trait SmbusBus: Send + Sync {
    fn info(&self) -> &SmbusBusInfo;
    fn write_quick(&self, addr: u8, read_write: bool) -> Result<()>;
    fn read_byte(&self, addr: u8) -> Result<u8>;
    fn write_byte(&self, addr: u8, val: u8) -> Result<()>;
    fn read_byte_data(&self, addr: u8, cmd: u8) -> Result<u8>;
    fn write_byte_data(&self, addr: u8, cmd: u8, val: u8) -> Result<()>;
    fn read_word_data(&self, addr: u8, cmd: u8) -> Result<u16>;
    fn write_word_data(&self, addr: u8, cmd: u8, val: u16) -> Result<()>;
    fn read_block_data(&self, addr: u8, cmd: u8) -> Result<Vec<u8>>;
    fn write_block_data(&self, addr: u8, cmd: u8, data: &[u8]) -> Result<()>;
    /// Total SMBus transactions issued on this bus (for diagnostics/profiling).
    fn tx_count(&self) -> u64 {
        0
    }
}

/// Enumerates SMBus host controller buses.
pub trait SmbusBackend: Send + Sync {
    fn name(&self) -> &str;
    fn enumerate(&self) -> Result<Vec<Arc<dyn SmbusBus>>>;
    /// Release open kernel handles (e.g. before system sleep).
    fn release(&self) {}
}

// ---------------------------------------------------------------------------------------------
// SMBIOS Type 17 (read-only memory module metadata, zero SMBus traffic)
// ---------------------------------------------------------------------------------------------

/// Memory module info extracted from SMBIOS Type 17 (Physical Memory Device).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmbiosDimmInfo {
    pub device_locator: String,
    pub bank_label: String,
    pub manufacturer: String,
    pub part_number: String,
    pub serial_number: String,
    /// SMBIOS Memory Type byte (`0x1A` = 26 = DDR4, `0x22` = 34 = DDR5).
    pub memory_type: u8,
    pub speed_mts: u16,
    pub size_mb: u64,
}

impl SmbiosDimmInfo {
    pub fn memory_type_name(&self) -> &'static str {
        match self.memory_type {
            0x1A => "DDR4",
            0x22 => "DDR5",
            0x18 => "DDR3",
            0x23 => "LPDDR5",
            0x1E => "LPDDR4",
            _ => "Unknown",
        }
    }
}

/// One SMBIOS structure: type, formatted area and its strings.
struct SmbiosStructure<'a> {
    ty: u8,
    formatted: &'a [u8],
    strings: Vec<String>,
}

impl SmbiosStructure<'_> {
    /// The string whose 1-based number is at `offset`; empty if there is none.
    fn string(&self, offset: usize) -> String {
        let number = self.formatted.get(offset).copied().unwrap_or(0);
        usize::from(number)
            .checked_sub(1)
            .and_then(|i| self.strings.get(i).cloned())
            .unwrap_or_default()
    }
}

/// Split a raw SMBIOS table stream, up to the end-of-table structure.
fn smbios_structures(table: &[u8]) -> Vec<SmbiosStructure<'_>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 4 <= table.len() {
        let ty = table[pos];
        let len = table[pos + 1] as usize;
        if len < 4 || pos + len > table.len() {
            break;
        }
        let formatted = &table[pos..pos + len];
        // Scan double-NUL terminated string section.
        let mut str_pos = pos + len;
        let mut strings: Vec<String> = Vec::new();
        while str_pos < table.len() {
            if table[str_pos] == 0 {
                if strings.is_empty() {
                    // Empty string section ends with two NUL bytes (00 00).
                    if table.get(str_pos + 1) == Some(&0) {
                        str_pos += 2;
                    } else {
                        str_pos += 1;
                    }
                } else {
                    str_pos += 1;
                }
                break;
            }
            let start = str_pos;
            while str_pos < table.len() && table[str_pos] != 0 {
                str_pos += 1;
            }
            let s = String::from_utf8_lossy(&table[start..str_pos])
                .trim()
                .to_owned();
            strings.push(s);
            if str_pos < table.len() {
                str_pos += 1; // consume NUL
            }
        }
        if ty == 127 {
            break;
        }
        out.push(SmbiosStructure {
            ty,
            formatted,
            strings,
        });
        pos = str_pos;
    }
    out
}

/// Parse SMBIOS Type 17 (Memory Device) entries from a raw SMBIOS table stream.
pub fn parse_smbios_type17(table: &[u8]) -> Vec<SmbiosDimmInfo> {
    let mut out = Vec::new();
    for s in smbios_structures(table) {
        let formatted = s.formatted;
        if s.ty != 17 || formatted.len() < 0x1B {
            continue;
        }
        let size_raw = u16::from_le_bytes([formatted[0x0C], formatted[0x0D]]);
        let size_mb = if size_raw == 0 || size_raw == 0xFFFF {
            0
        } else if size_raw == 0x7FFF && formatted.len() >= 0x20 {
            u32::from_le_bytes([
                formatted[0x1C],
                formatted[0x1D],
                formatted[0x1E],
                formatted[0x1F],
            ]) as u64
        } else if (size_raw & 0x8000) != 0 {
            // Size in KB
            u64::from(size_raw & 0x7FFF) / 1024
        } else {
            u64::from(size_raw)
        };
        if size_mb > 0 {
            out.push(SmbiosDimmInfo {
                device_locator: s.string(0x10),
                bank_label: s.string(0x11),
                memory_type: formatted[0x12],
                speed_mts: u16::from_le_bytes([formatted[0x15], formatted[0x16]]),
                manufacturer: s.string(0x17),
                serial_number: s.string(0x18),
                part_number: s.string(0x1A),
                size_mb,
            });
        }
    }
    out
}

/// BIOS version (type 0) and the first baseboard (type 2) of a raw SMBIOS table stream.
pub fn parse_smbios_board(table: &[u8]) -> BoardInfo {
    let all = smbios_structures(table);
    let find = |ty, offset| {
        all.iter()
            .find(|s| s.ty == ty)
            .map(|s| s.string(offset))
            .unwrap_or_default()
    };
    BoardInfo {
        vendor: find(2, 0x04),
        product: find(2, 0x05),
        bios_version: find(0, 0x05),
    }
}

// ---------------------------------------------------------------------------------------------
// Virtual SMBus for tests
// ---------------------------------------------------------------------------------------------

/// One logged SMBus transaction on a [`VirtualSmbusBus`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmbusTransfer {
    WriteQuick { addr: u8, read_write: bool },
    ReadByte { addr: u8 },
    WriteByte { addr: u8, val: u8 },
    ReadByteData { addr: u8, cmd: u8 },
    WriteByteData { addr: u8, cmd: u8, val: u8 },
    ReadWordData { addr: u8, cmd: u8 },
    WriteWordData { addr: u8, cmd: u8, val: u16 },
    ReadBlockData { addr: u8, cmd: u8 },
    WriteBlockData { addr: u8, cmd: u8, data: Vec<u8> },
}

/// Simulated slave(s) behind a virtual SMBus. Returning `Err` simulates a NAK.
pub trait SmbusSlave: Send {
    fn write_quick(&mut self, addr: u8, read_write: bool) -> Result<()> {
        let _ = (addr, read_write);
        Err(Error::Transport("nak".into()))
    }
    fn read_byte(&mut self, addr: u8) -> Result<u8> {
        let _ = addr;
        Err(Error::Transport("nak".into()))
    }
    fn write_byte(&mut self, addr: u8, val: u8) -> Result<()> {
        let _ = (addr, val);
        Err(Error::Transport("nak".into()))
    }
    fn read_byte_data(&mut self, addr: u8, cmd: u8) -> Result<u8> {
        let _ = (addr, cmd);
        Err(Error::Transport("nak".into()))
    }
    fn write_byte_data(&mut self, addr: u8, cmd: u8, val: u8) -> Result<()> {
        let _ = (addr, cmd, val);
        Err(Error::Transport("nak".into()))
    }
    fn read_word_data(&mut self, addr: u8, cmd: u8) -> Result<u16> {
        let _ = (addr, cmd);
        Err(Error::Transport("nak".into()))
    }
    fn write_word_data(&mut self, addr: u8, cmd: u8, val: u16) -> Result<()> {
        let _ = (addr, cmd, val);
        Err(Error::Transport("nak".into()))
    }
    fn read_block_data(&mut self, addr: u8, cmd: u8) -> Result<Vec<u8>> {
        let _ = (addr, cmd);
        Err(Error::Transport("nak".into()))
    }
    fn write_block_data(&mut self, addr: u8, cmd: u8, data: &[u8]) -> Result<()> {
        let _ = (addr, cmd, data);
        Err(Error::Transport("nak".into()))
    }
}

pub struct VirtualSmbusBus {
    info: SmbusBusInfo,
    slave: Mutex<Box<dyn SmbusSlave>>,
    log: Mutex<Vec<SmbusTransfer>>,
}

impl VirtualSmbusBus {
    pub fn new(info: SmbusBusInfo, slave: Box<dyn SmbusSlave>) -> Arc<Self> {
        Arc::new(Self {
            info,
            slave: Mutex::new(slave),
            log: Mutex::new(Vec::new()),
        })
    }

    pub fn transfers(&self) -> Vec<SmbusTransfer> {
        self.log.lock().clone()
    }

    pub fn clear_transfers(&self) {
        self.log.lock().clear();
    }
}

impl SmbusBus for VirtualSmbusBus {
    fn info(&self) -> &SmbusBusInfo {
        &self.info
    }

    fn write_quick(&self, addr: u8, read_write: bool) -> Result<()> {
        check_smbus_addr(addr, true)?;
        self.log
            .lock()
            .push(SmbusTransfer::WriteQuick { addr, read_write });
        self.slave.lock().write_quick(addr, read_write)
    }

    fn read_byte(&self, addr: u8) -> Result<u8> {
        check_smbus_addr(addr, false)?;
        self.log.lock().push(SmbusTransfer::ReadByte { addr });
        self.slave.lock().read_byte(addr)
    }

    fn write_byte(&self, addr: u8, val: u8) -> Result<()> {
        check_smbus_addr(addr, true)?;
        self.log.lock().push(SmbusTransfer::WriteByte { addr, val });
        self.slave.lock().write_byte(addr, val)
    }

    fn read_byte_data(&self, addr: u8, cmd: u8) -> Result<u8> {
        check_smbus_addr(addr, false)?;
        self.log
            .lock()
            .push(SmbusTransfer::ReadByteData { addr, cmd });
        self.slave.lock().read_byte_data(addr, cmd)
    }

    fn write_byte_data(&self, addr: u8, cmd: u8, val: u8) -> Result<()> {
        check_smbus_addr(addr, true)?;
        self.log
            .lock()
            .push(SmbusTransfer::WriteByteData { addr, cmd, val });
        self.slave.lock().write_byte_data(addr, cmd, val)
    }

    fn read_word_data(&self, addr: u8, cmd: u8) -> Result<u16> {
        check_smbus_addr(addr, false)?;
        self.log
            .lock()
            .push(SmbusTransfer::ReadWordData { addr, cmd });
        self.slave.lock().read_word_data(addr, cmd)
    }

    fn write_word_data(&self, addr: u8, cmd: u8, val: u16) -> Result<()> {
        check_smbus_addr(addr, true)?;
        self.log
            .lock()
            .push(SmbusTransfer::WriteWordData { addr, cmd, val });
        self.slave.lock().write_word_data(addr, cmd, val)
    }

    fn read_block_data(&self, addr: u8, cmd: u8) -> Result<Vec<u8>> {
        check_smbus_addr(addr, false)?;
        self.log
            .lock()
            .push(SmbusTransfer::ReadBlockData { addr, cmd });
        self.slave.lock().read_block_data(addr, cmd)
    }

    fn write_block_data(&self, addr: u8, cmd: u8, data: &[u8]) -> Result<()> {
        check_smbus_addr(addr, true)?;
        if data.len() > SMBUS_BLOCK_MAX {
            return Err(Error::InvalidArgument(format!(
                "SMBus block write length {} exceeds {SMBUS_BLOCK_MAX}",
                data.len()
            )));
        }
        self.log.lock().push(SmbusTransfer::WriteBlockData {
            addr,
            cmd,
            data: data.to_vec(),
        });
        self.slave.lock().write_block_data(addr, cmd, data)
    }

    fn tx_count(&self) -> u64 {
        self.log.lock().len() as u64
    }
}

/// Test backend returning registered virtual SMBus buses.
#[derive(Default)]
pub struct VirtualSmbusBackend {
    buses: Mutex<HashMap<String, Arc<dyn SmbusBus>>>,
}

impl VirtualSmbusBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_bus(&self, bus: Arc<dyn SmbusBus>) {
        self.buses.lock().insert(bus.info().path.clone(), bus);
    }

    pub fn remove_bus(&self, path: &str) {
        self.buses.lock().remove(path);
    }
}

impl SmbusBackend for VirtualSmbusBackend {
    fn name(&self) -> &'static str {
        "virtual-smbus"
    }

    fn enumerate(&self) -> Result<Vec<Arc<dyn SmbusBus>>> {
        let mut list: Vec<_> = self.buses.lock().values().cloned().collect();
        list.sort_by(|a, b| a.info().path.cmp(&b.info().path));
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummySlave;
    impl SmbusSlave for DummySlave {
        fn read_byte_data(&mut self, addr: u8, cmd: u8) -> Result<u8> {
            Ok(addr ^ cmd)
        }
    }

    fn test_bus_info() -> SmbusBusInfo {
        SmbusBusInfo {
            path: "virtual-smbus:0".into(),
            adapter: "virtual".into(),
            controller: "PIIX4".into(),
            port: 0,
            io_base: 0x0B00,
            vendor_id: 0x1022,
            product_id: 0x790B,
            subsystem_vendor_id: 0x1043,
            subsystem_product_id: 0x8877,
            name: "Virtual PIIX4".into(),
        }
    }

    #[test]
    fn spd_write_guard_blocks_all_spd_and_page_addresses() {
        let bus = VirtualSmbusBus::new(test_bus_info(), Box::new(DummySlave));
        for addr in 0x50..=0x57 {
            assert!(bus.read_byte_data(addr, 0x00).is_ok());
            assert!(bus.write_quick(addr, false).is_err());
            assert!(bus.write_byte(addr, 0).is_err());
            assert!(bus.write_byte_data(addr, 0x0B, 0).is_err());
            assert!(bus.write_word_data(addr, 0, 0).is_err());
            assert!(bus.write_block_data(addr, 0, &[1]).is_err());
        }
        for addr in [0x36, 0x37] {
            assert!(bus.write_byte(addr, 0).is_err());
            assert!(bus.write_byte_data(addr, 0, 0).is_err());
        }
        assert!(bus.read_byte(0x7E).is_err());
        assert!(bus.write_byte(0x7E, 0).is_err());
    }

    #[test]
    fn smbios_type17_parses_populated_dimms() {
        // Minimal SMBIOS Type 17 record (length 0x1B = 27) + end-of-table Type 127.
        let mut raw = vec![0u8; 0x1B];
        raw[0] = 17; // Type 17
        raw[1] = 0x1B; // Length
        raw[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes()); // 16384 MB
        raw[0x10] = 1; // DeviceLocator
        raw[0x11] = 2; // BankLabel
        raw[0x12] = 0x22; // DDR5
        raw[0x15..0x17].copy_from_slice(&4800u16.to_le_bytes());
        raw[0x17] = 3; // Manufacturer
        raw[0x18] = 4; // SerialNumber
        raw[0x1A] = 5; // PartNumber
        raw.extend_from_slice(b"DIMM_A1\0P0 CHANNEL A\0Team Group Inc\0\0UD5-6000\0\0");
        // Oops: string 4 was empty? Wait: an empty string in SMBIOS wouldn't be referenced; put real serial.
        let mut raw2 = vec![0u8; 0x1B];
        raw2[0] = 17;
        raw2[1] = 0x1B;
        raw2[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        raw2[0x10] = 1;
        raw2[0x11] = 2;
        raw2[0x12] = 0x22;
        raw2[0x15..0x17].copy_from_slice(&4800u16.to_le_bytes());
        raw2[0x17] = 3;
        raw2[0x18] = 4;
        raw2[0x1A] = 5;
        raw2.extend_from_slice(b"DIMM_A1\0P0 CHANNEL A\0Team Group Inc\x0000001234\0UD5-6000\0\0");
        raw2.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
        let dimms = parse_smbios_type17(&raw2);
        assert_eq!(dimms.len(), 1);
        assert_eq!(dimms[0].manufacturer, "Team Group Inc");
        assert_eq!(dimms[0].part_number, "UD5-6000");
        assert_eq!(dimms[0].memory_type, 0x22);
        assert_eq!(dimms[0].speed_mts, 4800);
        assert_eq!(dimms[0].size_mb, 16384);
    }

    #[test]
    fn smbios_board_and_bios_version() {
        let mut table = vec![0, 0x18, 0, 0, 1, 2];
        table.resize(0x18, 0);
        table.extend(b"AMI\x000820\0\0");
        table.extend([2, 8, 2, 0, 1, 2, 0, 0]);
        table.extend(b"ASUSTeK COMPUTER INC.\0TUF GAMING B560-PLUS WIFI\0\0");
        table.extend([127, 4, 3, 0, 0, 0]);
        let board = parse_smbios_board(&table);
        assert_eq!(board.vendor, "ASUSTeK COMPUTER INC.");
        assert_eq!(board.product, "TUF GAMING B560-PLUS WIFI");
        assert_eq!(board.bios_version, "0820");
        assert_eq!(parse_smbios_board(&[]), BoardInfo::default());
    }
}
