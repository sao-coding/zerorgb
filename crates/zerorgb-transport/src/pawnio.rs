//! PawnIO SMBus backend for Windows.
//!
//! Ported from OpenRGB `i2c_smbus/Windows/i2c_smbus_pawnio.cpp` (SPDX-License-Identifier:
//! GPL-2.0-or-later, Stephen Horvath) and adapted for `zerorgb` (AGPL-3.0-or-later).
//!
//! Loads `PawnIOLib.dll` dynamically at runtime (no link-time dependency) and executes signed
//! `PawnIO.Modules` SMBus bytecode modules (`LGPL-2.1-or-later`, namazso / Steve-Tech /
//! Adam Honse). All SMBus transactions acquire `Global\Access_SMBUS.HTP.Method`.

use std::sync::Arc;

use zerorgb_core::Result;

use crate::smbus::{SmbusBackend, SmbusBus};

mod win {
    use std::borrow::Cow;
    use std::ffi::{c_char, CStr};
    use std::marker::PhantomData;
    use std::path::PathBuf;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libloading::Library;
    use parking_lot::Mutex;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, E_ACCESSDENIED, HANDLE, WAIT_ABANDONED,
        WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject, SYNCHRONIZATION_ACCESS_RIGHTS,
    };
    use zerorgb_core::{Error, Result};

    use crate::smbus::{check_smbus_addr, SmbusBus, SmbusBusInfo, SMBUS_BLOCK_MAX};
    use crate::superio::{
        it87::{self, EcSwitch},
        nct668x, nct677x, BoardInfo, CombinedFans, FanChip, FanController, FanOutput, PortIo,
        SlotReport,
    };

    const GLOBAL_SMBUS_MUTEX: &str = "Global\\Access_SMBUS.HTP.Method";
    const GLOBAL_MUTEX_TIMEOUT_MS: u32 = 5_000;

    // Sleep mode constants from PawnIO.Modules sleepmode.inc / OpenRGB i2c_smbus_pawnio.h.
    // Default is 0 (ALWAYSBUSY) to avoid ~15.6ms Windows timer-tick stalls per SMBus transaction.
    const PAWNIO_SLEEPMODE_ALWAYSBUSY: u64 = 0;
    const PAWNIO_SLEEPMODE_SHORTBUSY: u64 = 1;
    const PAWNIO_SLEEPMODE_ALWAYSSLEEP: u64 = 2;

    pub(crate) fn parse_sleep_mode(raw: Option<&str>) -> u64 {
        let Some(raw) = raw else {
            return PAWNIO_SLEEPMODE_ALWAYSBUSY;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return PAWNIO_SLEEPMODE_ALWAYSBUSY;
        }
        if let Ok(
            v @ (PAWNIO_SLEEPMODE_ALWAYSBUSY
            | PAWNIO_SLEEPMODE_SHORTBUSY
            | PAWNIO_SLEEPMODE_ALWAYSSLEEP),
        ) = trimmed.parse::<u64>()
        {
            v
        } else {
            tracing::warn!(
                value = raw,
                "invalid ZERORGB_SMBUS_SLEEP_MODE (expected 0, 1, or 2), falling back to 0 (ALWAYSBUSY)"
            );
            PAWNIO_SLEEPMODE_ALWAYSBUSY
        }
    }

    fn configured_sleep_mode() -> u64 {
        parse_sleep_mode(std::env::var("ZERORGB_SMBUS_SLEEP_MODE").ok().as_deref())
    }

    // SMBus protocol constants matching Linux i2c-dev / OpenRGB i2c_smbus.h / PawnIO.Modules.
    const I2C_SMBUS_WRITE: u64 = 0;
    const I2C_SMBUS_READ: u64 = 1;
    const I2C_SMBUS_QUICK: u64 = 0;
    const I2C_SMBUS_BYTE: u64 = 1;
    const I2C_SMBUS_BYTE_DATA: u64 = 2;
    const I2C_SMBUS_WORD_DATA: u64 = 3;
    const I2C_SMBUS_BLOCK_DATA: u64 = 5;

    // Embedded signed PawnIO.Modules 0.2.12 SMBus binaries (LGPL-2.1-or-later).
    const MOD_I801: &[u8] = include_bytes!("pawnio_modules/SmbusI801.bin");
    const MOD_PIIX4: &[u8] = include_bytes!("pawnio_modules/SmbusPIIX4.bin");
    const MOD_NCT6793: &[u8] = include_bytes!("pawnio_modules/SmbusNCT6793.bin");
    const MOD_SKYLAKE_IMC: &[u8] = include_bytes!("pawnio_modules/SmbusIntelSkylakeIMC.bin");

    // Embedded signed PawnIO.Modules 0.2.12 CPU binaries (LGPL-2.1-or-later), used for the CPU
    // package temperature only (ioctl_read_smn on AMD, read-only MSRs on Intel).
    const MOD_AMD_FAMILY17: &[u8] = include_bytes!("pawnio_modules/AMDFamily17.bin");
    const MOD_INTEL_MSR: &[u8] = include_bytes!("pawnio_modules/IntelMSR.bin");

    const GLOBAL_PCI_MUTEX: &str = "Global\\Access_PCI";

    type PawnioVersionFn = unsafe extern "system" fn(version: *mut u32) -> i32;
    type PawnioOpenFn = unsafe extern "system" fn(handle: *mut HANDLE) -> i32;
    type PawnioLoadFn =
        unsafe extern "system" fn(handle: HANDLE, blob: *const u8, size: usize) -> i32;
    type PawnioExecuteFn = unsafe extern "system" fn(
        handle: HANDLE,
        name: *const c_char,
        in_buf: *const u64,
        in_size: usize,
        out_buf: *mut u64,
        out_size: usize,
        return_size: *mut usize,
    ) -> i32;
    type PawnioCloseFn = unsafe extern "system" fn(handle: HANDLE) -> i32;

    struct PawnIoApi {
        _lib: Library,
        version: PawnioVersionFn,
        open: PawnioOpenFn,
        load: PawnioLoadFn,
        execute: PawnioExecuteFn,
        close: PawnioCloseFn,
    }

    // SAFETY: Function pointers live inside `_lib` for the lifetime of `PawnIoApi`.
    unsafe impl Send for PawnIoApi {}
    unsafe impl Sync for PawnIoApi {}

    impl PawnIoApi {
        fn load_dll() -> Result<Arc<Self>> {
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    candidates.push(dir.join("PawnIOLib.dll"));
                }
            }
            if let Ok(pf) = std::env::var("ProgramFiles") {
                candidates.push(PathBuf::from(pf).join("PawnIO").join("PawnIOLib.dll"));
            }
            candidates.push(PathBuf::from(r"C:\Program Files\PawnIO\PawnIOLib.dll"));
            candidates.push(PathBuf::from("PawnIOLib.dll"));

            let mut last_err = String::new();
            let mut loaded: Option<Library> = None;
            for path in &candidates {
                match unsafe { Library::new(path) } {
                    Ok(lib) => {
                        tracing::debug!("loaded PawnIOLib from {}", path.display());
                        loaded = Some(lib);
                        break;
                    }
                    Err(e) => {
                        last_err = format!("{}: {e}", path.display());
                    }
                }
            }
            let lib = loaded.ok_or_else(|| {
                Error::NotFound(format!(
                    "PawnIOLib.dll not found (is PawnIO installed?); last error: {last_err}"
                ))
            })?;

            unsafe {
                let version = *lib
                    .get::<PawnioVersionFn>(b"pawnio_version\0")
                    .map_err(|e| Error::Transport(format!("pawnio_version missing: {e}")))?;
                let open = *lib
                    .get::<PawnioOpenFn>(b"pawnio_open\0")
                    .map_err(|e| Error::Transport(format!("pawnio_open missing: {e}")))?;
                let load = *lib
                    .get::<PawnioLoadFn>(b"pawnio_load\0")
                    .map_err(|e| Error::Transport(format!("pawnio_load missing: {e}")))?;
                let execute = *lib
                    .get::<PawnioExecuteFn>(b"pawnio_execute\0")
                    .map_err(|e| Error::Transport(format!("pawnio_execute missing: {e}")))?;
                let close = *lib
                    .get::<PawnioCloseFn>(b"pawnio_close\0")
                    .map_err(|e| Error::Transport(format!("pawnio_close missing: {e}")))?;

                let mut ver: u32 = 0;
                let hr = version(&raw mut ver);
                if hr != 0 {
                    return Err(map_hr("pawnio_version", hr));
                }
                tracing::info!(
                    "PawnIO library version {}.{}.{}",
                    (ver >> 16) & 0xFF,
                    (ver >> 8) & 0xFF,
                    ver & 0xFF
                );

                Ok(Arc::new(Self {
                    _lib: lib,
                    version,
                    open,
                    load,
                    execute,
                    close,
                }))
            }
        }

        fn check_version(&self) -> Result<u32> {
            let mut ver: u32 = 0;
            let hr = unsafe { (self.version)(&raw mut ver) };
            if hr != 0 {
                return Err(map_hr("pawnio_version", hr));
            }
            Ok(ver)
        }
    }

    fn map_hr(op: &str, hr: i32) -> Error {
        let u = hr as u32;
        // E_ACCESSDENIED (0x80070005) or NTSTATUS STATUS_ACCESS_DENIED (0xC0000022 / 0xD0000022)
        if hr == E_ACCESSDENIED || u == 0x8007_0005 || u == 0xC000_0022 || u == 0xD000_0022 {
            return Error::PermissionDenied(format!(
                "{op}: access denied (0x{u:08X}); Administrator privileges are required for PawnIO"
            ));
        }
        // STATUS_IO_TIMEOUT (0xC00000B5 / 0xD00000B5)
        if u == 0xC000_00B5 || u == 0xD000_00B5 {
            return Error::Timeout;
        }
        Error::Transport(format!("{op} failed: HRESULT 0x{u:08X}"))
    }

    struct GlobalMutex {
        handle: HANDLE,
    }

    // SAFETY: Win32 mutex HANDLE can be waited/released/closed across threads (ownership tracking
    // is handled together with our process-local `parking_lot::Mutex` so only one thread enters
    // WaitForSingleObject + ReleaseMutex at a time).
    unsafe impl Send for GlobalMutex {}
    unsafe impl Sync for GlobalMutex {}

    impl GlobalMutex {
        fn open_or_create() -> Result<Self> {
            Self::open_named(GLOBAL_SMBUS_MUTEX)
        }

        fn open_named(mutex_name: &str) -> Result<Self> {
            let name: Vec<u16> = mutex_name
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let h = unsafe { CreateMutexW(null_mut(), 0, name.as_ptr()) };
            if !h.is_null() {
                return Ok(Self { handle: h });
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_ACCESS_DENIED {
                // SYNCHRONIZE = 0x00100000
                const SYNCHRONIZE_RIGHT: SYNCHRONIZATION_ACCESS_RIGHTS = 0x0010_0000;
                let h2 = unsafe { OpenMutexW(SYNCHRONIZE_RIGHT, 0, name.as_ptr()) };
                if !h2.is_null() {
                    return Ok(Self { handle: h2 });
                }
                return Err(Error::PermissionDenied(format!(
                    "cannot access global mutex {mutex_name} (os error {err})"
                )));
            }
            Err(Error::Transport(format!(
                "CreateMutexW({mutex_name}) failed: os error {err}"
            )))
        }

        fn acquire(&self) -> Result<GlobalMutexGuard<'_>> {
            self.acquire_within(GLOBAL_MUTEX_TIMEOUT_MS)
        }

        fn acquire_within(&self, timeout_ms: u32) -> Result<GlobalMutexGuard<'_>> {
            let wait = unsafe { WaitForSingleObject(self.handle, timeout_ms) };
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                if wait == WAIT_ABANDONED {
                    tracing::warn!("acquired abandoned global bus mutex");
                }
                Ok(GlobalMutexGuard {
                    handle: self.handle,
                    _marker: PhantomData,
                })
            } else {
                Err(Error::Timeout)
            }
        }
    }

    impl Drop for GlobalMutex {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    struct GlobalMutexGuard<'a> {
        handle: HANDLE,
        _marker: PhantomData<&'a GlobalMutex>,
    }

    impl Drop for GlobalMutexGuard<'_> {
        fn drop(&mut self) {
            unsafe {
                ReleaseMutex(self.handle);
            }
        }
    }

    struct PawnIoExecutor {
        api: Arc<PawnIoApi>,
        handle: HANDLE,
    }

    unsafe impl Send for PawnIoExecutor {}
    unsafe impl Sync for PawnIoExecutor {}

    impl PawnIoExecutor {
        fn open_and_load(api: Arc<PawnIoApi>, blob: &[u8]) -> Result<Self> {
            let mut handle: HANDLE = null_mut();
            let hr = unsafe { (api.open)(&raw mut handle) };
            if hr != 0 {
                return Err(map_hr("pawnio_open", hr));
            }
            if handle.is_null() {
                return Err(Error::Transport("pawnio_open returned null handle".into()));
            }
            let hr = unsafe { (api.load)(handle, blob.as_ptr(), blob.len()) };
            if hr != 0 {
                unsafe {
                    (api.close)(handle);
                }
                return Err(map_hr("pawnio_load", hr));
            }
            Ok(Self { api, handle })
        }

        fn execute(&self, name: &CStr, input: &[u64], output: &mut [u64]) -> Result<usize> {
            let mut ret_size: usize = 0;
            let in_ptr = if input.is_empty() {
                std::ptr::null()
            } else {
                input.as_ptr()
            };
            let out_ptr = if output.is_empty() {
                null_mut()
            } else {
                output.as_mut_ptr()
            };
            let hr = unsafe {
                (self.api.execute)(
                    self.handle,
                    name.as_ptr(),
                    in_ptr,
                    input.len(),
                    out_ptr,
                    output.len(),
                    &raw mut ret_size,
                )
            };
            if hr != 0 {
                return Err(map_hr(name.to_str().unwrap_or("pawnio_execute"), hr));
            }
            Ok(ret_size)
        }
    }

    impl Drop for PawnIoExecutor {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                let hr = unsafe { (self.api.close)(self.handle) };
                if hr != 0 {
                    tracing::warn!("pawnio_close failed: HRESULT 0x{:08X}", hr as u32);
                }
            }
        }
    }

    fn load_module_bytes<'a>(filename: &str, embedded: &'a [u8]) -> Cow<'a, [u8]> {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for candidate in [
                    dir.join(filename),
                    dir.join("pawnio-modules").join(filename),
                ] {
                    if let Ok(bytes) = std::fs::read(&candidate) {
                        tracing::debug!("using external PawnIO module {}", candidate.display());
                        return Cow::Owned(bytes);
                    }
                }
            }
        }
        Cow::Borrowed(embedded)
    }

    pub struct PawnioSmbusBus {
        info: SmbusBusInfo,
        exec: PawnIoExecutor,
        global_mutex: Arc<GlobalMutex>,
        local_lock: Mutex<()>,
        tx_count: AtomicU64,
    }

    impl PawnioSmbusBus {
        fn xfer(
            &self,
            addr: u8,
            read_write: u64,
            cmd: u8,
            protocol: u64,
            in_data: &[u8],
        ) -> Result<[u8; 40]> {
            let is_write = read_write == I2C_SMBUS_WRITE;
            check_smbus_addr(addr, is_write)?;
            self.tx_count.fetch_add(1, Ordering::Relaxed);

            let mut in_buf = [0u64; 9];
            in_buf[0] = u64::from(addr);
            in_buf[1] = read_write;
            in_buf[2] = u64::from(cmd);
            in_buf[3] = protocol;
            if !in_data.is_empty() {
                let mut raw = [0u8; 40];
                let copy_len = in_data.len().min(raw.len());
                raw[..copy_len].copy_from_slice(&in_data[..copy_len]);
                for (i, chunk) in raw.as_chunks::<8>().0.iter().enumerate() {
                    in_buf[4 + i] = u64::from_le_bytes(*chunk);
                }
            }

            let mut out_buf = [0u64; 5];
            {
                let _local = self.local_lock.lock();
                let _global = self.global_mutex.acquire()?;
                self.exec
                    .execute(c"ioctl_smbus_xfer", &in_buf, &mut out_buf)?;
            }

            let mut out_bytes = [0u8; 40];
            for (i, word) in out_buf.iter().enumerate() {
                out_bytes[i * 8..(i + 1) * 8].copy_from_slice(&word.to_le_bytes());
            }
            Ok(out_bytes)
        }
    }

    impl SmbusBus for PawnioSmbusBus {
        fn info(&self) -> &SmbusBusInfo {
            &self.info
        }

        fn write_quick(&self, addr: u8, read_write: bool) -> Result<()> {
            let rw = if read_write {
                I2C_SMBUS_READ
            } else {
                I2C_SMBUS_WRITE
            };
            // Always guard quick commands on SPD/page addresses regardless of direction bit.
            check_smbus_addr(addr, true)?;
            self.xfer(addr, rw, 0, I2C_SMBUS_QUICK, &[])?;
            Ok(())
        }

        fn read_byte(&self, addr: u8) -> Result<u8> {
            let out = self.xfer(addr, I2C_SMBUS_READ, 0, I2C_SMBUS_BYTE, &[])?;
            Ok(out[0])
        }

        fn write_byte(&self, addr: u8, val: u8) -> Result<()> {
            self.xfer(addr, I2C_SMBUS_WRITE, val, I2C_SMBUS_BYTE, &[])?;
            Ok(())
        }

        fn read_byte_data(&self, addr: u8, cmd: u8) -> Result<u8> {
            let out = self.xfer(addr, I2C_SMBUS_READ, cmd, I2C_SMBUS_BYTE_DATA, &[])?;
            Ok(out[0])
        }

        fn write_byte_data(&self, addr: u8, cmd: u8, val: u8) -> Result<()> {
            self.xfer(addr, I2C_SMBUS_WRITE, cmd, I2C_SMBUS_BYTE_DATA, &[val])?;
            Ok(())
        }

        fn read_word_data(&self, addr: u8, cmd: u8) -> Result<u16> {
            let out = self.xfer(addr, I2C_SMBUS_READ, cmd, I2C_SMBUS_WORD_DATA, &[])?;
            Ok(u16::from_le_bytes([out[0], out[1]]))
        }

        fn write_word_data(&self, addr: u8, cmd: u8, val: u16) -> Result<()> {
            self.xfer(
                addr,
                I2C_SMBUS_WRITE,
                cmd,
                I2C_SMBUS_WORD_DATA,
                &val.to_le_bytes(),
            )?;
            Ok(())
        }

        fn read_block_data(&self, addr: u8, cmd: u8) -> Result<Vec<u8>> {
            let out = self.xfer(addr, I2C_SMBUS_READ, cmd, I2C_SMBUS_BLOCK_DATA, &[])?;
            let len = (out[0] as usize).min(SMBUS_BLOCK_MAX);
            Ok(out[1..=len].to_vec())
        }

        fn write_block_data(&self, addr: u8, cmd: u8, data: &[u8]) -> Result<()> {
            if data.is_empty() || data.len() > SMBUS_BLOCK_MAX {
                return Err(Error::InvalidArgument(format!(
                    "SMBus block write length {} must be 1..={SMBUS_BLOCK_MAX}",
                    data.len()
                )));
            }
            let mut block = Vec::with_capacity(data.len() + 1);
            block.push(data.len() as u8);
            block.extend_from_slice(data);
            self.xfer(addr, I2C_SMBUS_WRITE, cmd, I2C_SMBUS_BLOCK_DATA, &block)?;
            Ok(())
        }

        fn tx_count(&self) -> u64 {
            self.tx_count.load(Ordering::Relaxed)
        }
    }

    fn query_identity(exec: &PawnIoExecutor) -> Result<(String, u16, u16, u16, u16, u16)> {
        let mut out = [0u64; 3];
        exec.execute(c"ioctl_identity", &[], &mut out)?;
        let raw_name = out[0].to_le_bytes();
        let ctrl = String::from_utf8_lossy(raw_name.split(|&b| b == 0).next().unwrap_or(&raw_name))
            .trim()
            .to_owned();
        let io_base = out[1] as u16;
        let ids = out[2];
        let vendor_id = (ids & 0xFFFF) as u16;
        let product_id = ((ids >> 16) & 0xFFFF) as u16;
        let subsystem_vendor_id = ((ids >> 32) & 0xFFFF) as u16;
        let subsystem_product_id = ((ids >> 48) & 0xFFFF) as u16;
        Ok((
            ctrl,
            io_base,
            vendor_id,
            product_id,
            subsystem_vendor_id,
            subsystem_product_id,
        ))
    }

    fn build_bus(
        exec: PawnIoExecutor,
        global_mutex: Arc<GlobalMutex>,
        slug: &str,
        port: u8,
    ) -> Arc<dyn SmbusBus> {
        let sleep_mode = configured_sleep_mode();
        if let Err(e) = exec.execute(c"ioctl_set_sleep_mode", &[sleep_mode], &mut []) {
            tracing::debug!("PawnIO {slug} ioctl_set_sleep_mode({sleep_mode}) failed: {e}");
        } else {
            tracing::debug!(bus = slug, sleep_mode, "PawnIO sleep mode configured");
        }
        let (controller, io_base, vendor_id, product_id, subsystem_vendor_id, subsystem_product_id) =
            query_identity(&exec).unwrap_or_else(|e| {
                tracing::debug!("PawnIO {slug} ioctl_identity failed: {e}");
                (slug.to_owned(), 0, 0, 0, 0, 0)
            });
        let info = SmbusBusInfo {
            path: format!("pawnio:{slug}"),
            adapter: "pawnio".into(),
            controller: controller.clone(),
            port,
            io_base,
            vendor_id,
            product_id,
            subsystem_vendor_id,
            subsystem_product_id,
            name: format!("PawnIO SMBus {controller} {port}"),
        };
        Arc::new(PawnioSmbusBus {
            info,
            exec,
            global_mutex,
            local_lock: Mutex::new(()),
            tx_count: AtomicU64::new(0),
        })
    }

    /// CPU package temperature through PawnIO (AMD Zen SMN THM register / Intel package
    /// thermal MSR). Read-only; the vendor is detected by which module accepts the CPU.
    pub struct CpuTemp {
        exec: PawnIoExecutor,
        kind: CpuKind,
        pci_mutex: GlobalMutex,
        tj_max: std::sync::atomic::AtomicU32,
    }

    #[derive(Clone, Copy)]
    enum CpuKind {
        Amd,
        Intel,
    }

    impl CpuTemp {
        pub fn open() -> Result<Self> {
            let api = PawnIoApi::load_dll()?;
            let pci_mutex = GlobalMutex::open_named(GLOBAL_PCI_MUTEX)?;
            let mut perm_err = None;
            for (kind, filename, embedded) in [
                (CpuKind::Amd, "AMDFamily17.bin", MOD_AMD_FAMILY17),
                (CpuKind::Intel, "IntelMSR.bin", MOD_INTEL_MSR),
            ] {
                let blob = load_module_bytes(filename, embedded);
                match PawnIoExecutor::open_and_load(Arc::clone(&api), &blob) {
                    Ok(exec) => {
                        return Ok(Self {
                            exec,
                            kind,
                            pci_mutex,
                            tj_max: std::sync::atomic::AtomicU32::new(0),
                        });
                    }
                    Err(e @ Error::PermissionDenied(_)) => {
                        perm_err.get_or_insert(e);
                    }
                    Err(e) => tracing::debug!(module = filename, "CPU module not loaded: {e}"),
                }
            }
            Err(perm_err
                .unwrap_or_else(|| Error::NotFound("no PawnIO module supports this CPU".into())))
        }

        pub fn name(&self) -> &'static str {
            match self.kind {
                CpuKind::Amd => "AMD Tctl/Tdie",
                CpuKind::Intel => "Intel package",
            }
        }

        pub fn read_celsius(&self) -> Result<f32> {
            match self.kind {
                CpuKind::Amd => {
                    let _g = self.pci_mutex.acquire()?;
                    let mut out = [0u64; 1];
                    self.exec
                        .execute(c"ioctl_read_smn", &[AMD_SMN_THM_CUR_TEMP], &mut out)?;
                    crate::cpu_temp::decode_amd_tctl(out[0] as u32)
                        .ok_or_else(|| Error::Transport("implausible AMD SMN temperature".into()))
                }
                CpuKind::Intel => {
                    let mut tj = self.tj_max.load(Ordering::Relaxed);
                    if tj == 0 {
                        let mut out = [0u64; 1];
                        self.exec.execute(
                            c"ioctl_read_msr",
                            &[MSR_IA32_TEMPERATURE_TARGET],
                            &mut out,
                        )?;
                        tj = crate::cpu_temp::decode_intel_tjmax(out[0]);
                        self.tj_max.store(tj, Ordering::Relaxed);
                    }
                    let mut out = [0u64; 1];
                    self.exec.execute(
                        c"ioctl_read_msr",
                        &[MSR_IA32_PACKAGE_THERM_STATUS],
                        &mut out,
                    )?;
                    crate::cpu_temp::decode_intel_package(tj, out[0])
                        .ok_or_else(|| Error::Transport("Intel package reading not valid".into()))
                }
            }
        }
    }

    const AMD_SMN_THM_CUR_TEMP: u64 = 0x0005_9800;
    const MSR_IA32_TEMPERATURE_TARGET: u64 = 0x1A2;
    const MSR_IA32_PACKAGE_THERM_STATUS: u64 = 0x1B1;

    // Embedded signed PawnIO.Modules 0.2.12 LPC I/O binary (LGPL-2.1-or-later), used to read
    // and control motherboard fans on a Super-IO chip.
    const MOD_LPC_IO: &[u8] = include_bytes!("pawnio_modules/LpcIO.bin");
    // Same release; reaches the second ITE controller of Gigabyte boards.
    const MOD_ISA_BRIDGE_EC: &[u8] = include_bytes!("pawnio_modules/IsaBridgeEC.bin");
    const GLOBAL_ISA_MUTEX: &str = "Global\\Access_ISABUS.HTP.Method";
    /// Super-IO configuration ports of slot 0 and slot 1.
    const SIO_PORTS: [u16; 2] = [0x2E, 0x4E];
    /// Logical devices of the hardware monitors.
    const NCT_LDN_HWM: u64 = 0x0B;
    const ITE_LDN_HWM: u64 = 0x04;
    /// Logical device through which the second firmware of an ITE chip is reached.
    const ITE_LDN_SMFI: u64 = 0x0F;
    /// A monitoring tool that holds the bus this long makes us skip the access; the caller tries
    /// again a second later.
    const FAN_OUTPUT_TIMEOUT_MS: u32 = 200;

    /// One Super-IO slot through PawnIO's LpcIO module. The module remembers the slot and the
    /// ports it may touch per handle, so every chip has its own.
    struct LpcSlot {
        exec: PawnIoExecutor,
        port: u16,
    }

    impl PortIo for LpcSlot {
        fn inb(&self, port: u16) -> Result<u8> {
            self.read(c"ioctl_pio_inb", u64::from(port))
                .map(|v| v as u8)
        }

        fn outb(&self, port: u16, value: u8) -> Result<()> {
            self.exec.execute(
                c"ioctl_pio_outb",
                &[u64::from(port), u64::from(value)],
                &mut [],
            )?;
            Ok(())
        }
    }

    /// What a slot holds, as far as the configuration registers tell.
    struct Found {
        report: SlotReport,
        ite: bool,
        revision: u8,
        /// ITE only: the second firmware may be running.
        smfi: bool,
    }

    impl LpcSlot {
        fn open(api: &Arc<PawnIoApi>, slot: usize) -> Result<Self> {
            let blob = load_module_bytes("LpcIO.bin", MOD_LPC_IO);
            let exec = PawnIoExecutor::open_and_load(Arc::clone(api), &blob)?;
            exec.execute(c"ioctl_select_slot", &[slot as u64], &mut [])?;
            Ok(Self {
                exec,
                port: SIO_PORTS[slot],
            })
        }

        fn read(&self, op: &CStr, arg: u64) -> Result<u64> {
            let mut out = [0u64; 1];
            self.exec.execute(op, &[arg], &mut out)?;
            Ok(out[0])
        }

        fn config_word(&self, reg: u64) -> Result<u16> {
            self.read(c"ioctl_superio_inw", reg).map(|v| v as u16)
        }

        fn config_byte(&self, reg: u64) -> Result<u8> {
            self.read(c"ioctl_superio_inb", reg).map(|v| v as u8)
        }

        fn set_config(&self, reg: u64, value: u64) -> Result<()> {
            self.exec
                .execute(c"ioctl_superio_outb", &[reg, value], &mut [])?;
            Ok(())
        }

        fn enter(&self, keys: &[u8]) -> Result<()> {
            keys.iter().try_for_each(|&k| self.outb(self.port, k))
        }

        /// Make the module allow the chip's ports and return the hardware monitor's base.
        fn monitor_base(&self, ldn: u64) -> Result<Option<u16>> {
            self.exec.execute(c"ioctl_find_bars", &[], &mut [])?;
            self.set_config(0x07, ldn)?;
            let base = self.config_word(0x60)? & 0xFFF8;
            Ok((base >= 0x100 && base != 0xFFF8).then_some(base))
        }

        /// Find out what is in the slot. Always leaves configuration mode again. The caller
        /// holds the ISA bus.
        fn probe(&self) -> Result<Option<Found>> {
            self.enter(&[0x87, 0x87])?;
            let found = self.probe_nuvoton();
            let exit = self.enter(&[0xAA]);
            let nuvoton = found?;
            exit?;
            if nuvoton.as_ref().is_some_and(|f| f.report.name.is_some()) {
                return Ok(nuvoton);
            }

            // The second chip of Gigabyte boards stays in configuration mode, and entering it
            // again corrupts its id.
            let second = self.port == SIO_PORTS[1];
            let entered = second && !matches!(self.config_word(0x20)?, 0 | 0xFFFF);
            if !entered {
                self.enter(&[0x87, 0x01, 0x55, if second { 0xAA } else { 0x55 }])?;
            }
            let found = self.probe_ite();
            if !second {
                let _ = self.set_config(0x02, 0x02);
            }
            Ok(found?.or(nuvoton))
        }

        fn probe_nuvoton(&self) -> Result<Option<Found>> {
            let id = self.config_word(0x20)?;
            if matches!(id, 0 | 0xFFFF) {
                return Ok(None);
            }
            let name = nct677x::identify(id)
                .map(|(name, _)| name)
                .or_else(|| nct668x::identify(id));
            let base = match name {
                Some(_) => self.monitor_base(NCT_LDN_HWM)?,
                None => None,
            };
            if base.is_some() && nct677x::has_io_space_lock(id) {
                let options = self.config_byte(0x28)?;
                if options & 0x10 != 0 {
                    self.set_config(0x28, u64::from(options & !0x10))?;
                }
            }
            Ok(Some(Found {
                report: SlotReport {
                    port: self.port,
                    id,
                    name: name.map(str::to_owned),
                    base,
                },
                ite: false,
                revision: 0,
                smfi: false,
            }))
        }

        fn probe_ite(&self) -> Result<Option<Found>> {
            let id = self.config_word(0x20)?;
            let Some(name) = it87::identify(id) else {
                return Ok(None);
            };
            let revision = self.config_byte(0x22)? & 0x0F;
            let base = self.monitor_base(ITE_LDN_HWM)?;
            let mut smfi = false;
            if self.port == SIO_PORTS[1] && it87::may_have_ec_firmware(id) {
                self.set_config(0x07, ITE_LDN_SMFI)?;
                smfi = self.config_byte(0x30)? != 0;
            }
            Ok(Some(Found {
                report: SlotReport {
                    port: self.port,
                    id,
                    name: Some(name.to_owned()),
                    base,
                },
                ite: true,
                revision,
                smfi,
            }))
        }

        /// The register level of a supported chip; `None` for any other.
        fn chip(
            &self,
            api: &Arc<PawnIoApi>,
            found: &Found,
            board: &BoardInfo,
        ) -> Result<Option<Box<dyn FanChip>>> {
            let SlotReport { id, base, .. } = found.report;
            let Some(base) = base else {
                return Ok(None);
            };
            if !found.ite {
                if let Some(chip) = nct677x::Nct677x::new(id, base) {
                    return Ok(Some(Box::new(chip)));
                }
                return Ok(nct668x::Nct668x::new(id, base, board)
                    .map(|chip| Box::new(chip) as Box<dyn FanChip>));
            }
            let gigabyte = board.vendor.to_ascii_lowercase().contains("gigabyte");
            let ec = if gigabyte && found.smfi {
                GigabyteEc::open(api)
            } else {
                None
            };
            let chip = it87::It87::new(self, id, found.revision, base, gigabyte, ec)?;
            Ok(Some(Box::new(chip)))
        }
    }

    /// Enable byte of the fan firmware on the second ITE chip of Gigabyte boards, through
    /// PawnIO's IsaBridgeEC module. The caller holds the ISA bus.
    struct GigabyteEc {
        exec: PawnIoExecutor,
    }

    /// The firmware is there but we cannot reach it, so the outputs must not be taken over.
    struct UnreachableEc(String);

    impl EcSwitch for UnreachableEc {
        fn read(&self) -> Result<u8> {
            Err(Error::Transport(self.0.clone()))
        }
        fn write(&self, _value: u8) -> Result<()> {
            Err(Error::Transport(self.0.clone()))
        }
    }

    impl GigabyteEc {
        const SLOT: u64 = 1;
        const ENABLE: u64 = 0x947;
        /// States of the ISA bridge: as found, and decoding the second chip's memory.
        const BRIDGE_ORIGINAL: u64 = u64::MAX;
        const BRIDGE_SLOT_1: u64 = 2;
        /// The firmware needs a moment to stop or start.
        const SETTLE: Duration = Duration::from_millis(500);

        fn open(api: &Arc<PawnIoApi>) -> Option<Box<dyn EcSwitch>> {
            let result: Result<Option<Self>> = (|| {
                let blob = load_module_bytes("IsaBridgeEC.bin", MOD_ISA_BRIDGE_EC);
                let exec = PawnIoExecutor::open_and_load(Arc::clone(api), &blob)?;
                let mut windows = [0u64; 6];
                exec.execute(c"ioctl_find_superio_mmio", &[], &mut windows)?;
                if windows[3] == 0 {
                    return Ok(None);
                }
                let ec = Self { exec };
                // 0xFF: nothing answers there.
                Ok((ec.read()? != 0xFF).then_some(ec))
            })();
            match result {
                Ok(ec) => ec.map(|ec| Box::new(ec) as Box<dyn EcSwitch>),
                Err(e) => {
                    tracing::warn!("cannot reach the board's second fan firmware: {e}");
                    Some(Box::new(UnreachableEc(format!(
                        "cannot reach the board's second fan firmware: {e}"
                    ))))
                }
            }
        }

        /// Map the chip's memory and make the bridge decode it, only for as long as needed.
        fn access(&self, write: Option<u8>) -> Result<u8> {
            self.exec.execute(c"ioctl_map_superio_mmio", &[], &mut [])?;
            let result: Result<u8> = (|| {
                self.exec.execute(
                    c"ioctl_iomem_mmio_set_state",
                    &[Self::BRIDGE_SLOT_1],
                    &mut [],
                )?;
                let mut out = [0u64; 1];
                let (kind, value) = write.map_or((0, 0), |v| (1, u64::from(v)));
                self.exec.execute(
                    c"ioctl_access_superio_mmio",
                    &[Self::SLOT, Self::ENABLE, 1, kind, value],
                    &mut out,
                )?;
                Ok(out[0] as u8)
            })();
            let bridge = self.exec.execute(
                c"ioctl_iomem_mmio_set_state",
                &[Self::BRIDGE_ORIGINAL],
                &mut [],
            );
            let unmap = self.exec.execute(c"ioctl_unmap_superio_mmio", &[], &mut []);
            let value = result?;
            bridge?;
            unmap?;
            Ok(value)
        }
    }

    impl EcSwitch for GigabyteEc {
        fn read(&self) -> Result<u8> {
            self.access(None)
        }

        fn write(&self, value: u8) -> Result<()> {
            self.access(Some(value))?;
            std::thread::sleep(Self::SETTLE);
            Ok(())
        }
    }

    /// Motherboard fans on one Super-IO chip.
    struct SuperIoFans {
        slot: LpcSlot,
        isa_mutex: GlobalMutex,
        chip: Box<dyn FanChip>,
    }

    /// The fans of all supported Super-IO chips.
    pub fn open_fans(board: &BoardInfo) -> Result<Box<dyn FanController>> {
        let api = PawnIoApi::load_dll()?;
        let mut parts: Vec<Box<dyn FanController>> = Vec::new();
        let mut last_error = None;
        for i in 0..SIO_PORTS.len() {
            let isa_mutex = GlobalMutex::open_named(GLOBAL_ISA_MUTEX)?;
            let slot = LpcSlot::open(&api, i)?;
            let chip = {
                let _g = isa_mutex.acquire()?;
                match slot.probe()? {
                    Some(found) => {
                        tracing::debug!("Super-IO slot {i}: {:x?}", found.report);
                        slot.chip(&api, &found, board)
                    }
                    None => Ok(None),
                }
            };
            match chip {
                Ok(Some(chip)) => parts.push(Box::new(SuperIoFans {
                    slot,
                    isa_mutex,
                    chip,
                })),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!("Super-IO slot {i}: {e}");
                    last_error = Some(e);
                }
            }
        }
        match (parts.len(), last_error) {
            (0, Some(e)) => Err(e),
            (0, None) => Err(Error::NotFound("no supported Super-IO chip".into())),
            (1, _) => Ok(parts.remove(0)),
            _ => Ok(Box::new(CombinedFans::new(parts))),
        }
    }

    /// What is in the Super-IO slots, supported or not.
    pub fn slots() -> Result<Vec<SlotReport>> {
        let api = PawnIoApi::load_dll()?;
        let isa_mutex = GlobalMutex::open_named(GLOBAL_ISA_MUTEX)?;
        let mut out = Vec::new();
        for i in 0..SIO_PORTS.len() {
            let slot = LpcSlot::open(&api, i)?;
            let _g = isa_mutex.acquire()?;
            out.extend(slot.probe()?.map(|found| found.report));
        }
        Ok(out)
    }

    impl FanController for SuperIoFans {
        fn chip_name(&self) -> &str {
            self.chip.name()
        }

        fn channels(&self) -> usize {
            self.chip.channels()
        }

        fn controllable(&self, channel: usize) -> bool {
            self.chip.controllable(channel)
        }

        fn label(&self, channel: usize) -> Option<&'static str> {
            self.chip.label(channel)
        }

        fn is_pump(&self, channel: usize) -> bool {
            self.chip.is_pump(channel)
        }

        fn read_rpms(&self) -> Result<Vec<Option<u32>>> {
            let _g = self.isa_mutex.acquire()?;
            self.chip.read_rpms(&self.slot)
        }

        fn read_duties(&self) -> Result<Vec<Option<u8>>> {
            let _g = self.isa_mutex.acquire()?;
            self.chip.read_duties(&self.slot)
        }

        fn read_output(&self, channel: usize) -> Result<FanOutput> {
            let _g = self.isa_mutex.acquire_within(FAN_OUTPUT_TIMEOUT_MS)?;
            self.chip.read_output(&self.slot, channel)
        }

        fn save(&self, channel: usize) -> Result<Vec<u8>> {
            let _g = self.isa_mutex.acquire_within(FAN_OUTPUT_TIMEOUT_MS)?;
            self.chip.save(&self.slot, channel)
        }

        fn set_duty(&mut self, channel: usize, duty: u8) -> Result<()> {
            let _g = self.isa_mutex.acquire_within(FAN_OUTPUT_TIMEOUT_MS)?;
            self.chip.set_duty(&self.slot, channel, duty)
        }

        fn restore(&mut self, channel: usize, saved: &[u8]) -> Result<()> {
            let _g = self.isa_mutex.acquire_within(FAN_OUTPUT_TIMEOUT_MS)?;
            self.chip.restore(&self.slot, channel, saved)
        }

        fn has_ec_firmware(&self) -> bool {
            self.chip.has_ec_firmware()
        }

        fn allow_ec_pause(&mut self, allow: bool) {
            self.chip.allow_ec_pause(allow);
        }
    }

    #[derive(Default)]
    struct State {
        api: Option<Arc<PawnIoApi>>,
        global_mutex: Option<Arc<GlobalMutex>>,
        buses: Vec<Arc<dyn SmbusBus>>,
        enumerated: bool,
        unavailable_reason: Option<String>,
    }

    pub struct PawnioBackend {
        state: Mutex<State>,
    }

    impl PawnioBackend {
        pub fn new() -> Self {
            Self {
                state: Mutex::new(State::default()),
            }
        }

        pub fn release(&self) {
            let mut st = self.state.lock();
            st.buses.clear();
            st.enumerated = false;
        }

        pub fn enumerate(&self) -> Result<Vec<Arc<dyn SmbusBus>>> {
            let enum_t0 = Instant::now();
            let mut st = self.state.lock();
            if st.enumerated {
                return Ok(st.buses.clone());
            }
            if let Some(reason) = &st.unavailable_reason {
                return Err(Error::NotFound(reason.clone()));
            }
            let api = if let Some(a) = &st.api {
                a.check_version()?;
                Arc::clone(a)
            } else {
                let dll_t0 = Instant::now();
                match PawnIoApi::load_dll() {
                    Ok(a) => {
                        tracing::debug!(
                            elapsed_ms = dll_t0.elapsed().as_secs_f64() * 1000.0,
                            "PawnIO DLL loaded"
                        );
                        st.api = Some(Arc::clone(&a));
                        a
                    }
                    Err(e) => {
                        tracing::info!("PawnIO unavailable: {e}");
                        st.unavailable_reason = Some(e.to_string());
                        return Err(e);
                    }
                }
            };

            let global_mutex = if let Some(m) = &st.global_mutex {
                Arc::clone(m)
            } else {
                let m = Arc::new(GlobalMutex::open_or_create()?);
                st.global_mutex = Some(Arc::clone(&m));
                m
            };

            let mut buses: Vec<Arc<dyn SmbusBus>> = Vec::new();
            let mut first_permission_err: Option<Error> = None;

            let mut try_open = |filename: &str, embedded: &[u8]| -> Option<PawnIoExecutor> {
                let mod_t0 = Instant::now();
                let blob = load_module_bytes(filename, embedded);
                match PawnIoExecutor::open_and_load(Arc::clone(&api), &blob) {
                    Ok(exec) => {
                        tracing::debug!(
                            module = filename,
                            elapsed_ms = mod_t0.elapsed().as_secs_f64() * 1000.0,
                            "PawnIO module loaded"
                        );
                        Some(exec)
                    }
                    Err(e @ Error::PermissionDenied(_)) => {
                        tracing::debug!(
                            module = filename,
                            elapsed_ms = mod_t0.elapsed().as_secs_f64() * 1000.0,
                            "PawnIO module permission denied"
                        );
                        if first_permission_err.is_none() {
                            first_permission_err = Some(e);
                        }
                        None
                    }
                    Err(e) => {
                        tracing::debug!(
                            module = filename,
                            elapsed_ms = mod_t0.elapsed().as_secs_f64() * 1000.0,
                            "PawnIO module not loaded: {e}"
                        );
                        None
                    }
                }
            };

            // 1. Intel i801 PCH SMBus
            if let Some(exec) = try_open("SmbusI801.bin", MOD_I801) {
                buses.push(build_bus(exec, Arc::clone(&global_mutex), "i801", 0));
            }

            // 2. AMD PIIX4 FCH SMBus - primary port 0 and auxiliary port 1
            for port in [0u8, 1u8] {
                if let Some(exec) = try_open("SmbusPIIX4.bin", MOD_PIIX4) {
                    let sel = {
                        let _g = global_mutex.acquire()?;
                        let mut prev = [0u64; 1];
                        exec.execute(c"ioctl_piix4_port_sel", &[u64::from(port)], &mut prev)
                    };
                    if let Err(e) = sel {
                        tracing::warn!("PawnIO PIIX4 port {port} select failed: {e}");
                    } else {
                        buses.push(build_bus(
                            exec,
                            Arc::clone(&global_mutex),
                            &format!("piix4_{port}"),
                            port,
                        ));
                    }
                }
            }

            // 3. Nuvoton NCT6793 Super I/O SMBus
            if let Some(exec) = try_open("SmbusNCT6793.bin", MOD_NCT6793) {
                buses.push(build_bus(exec, Arc::clone(&global_mutex), "NCT6793", 0));
            }

            // 4. Intel Skylake-X IMC SMBus (indices 0 and 1)
            for idx in [0u8, 1u8] {
                if let Some(exec) = try_open("SmbusIntelSkylakeIMC.bin", MOD_SKYLAKE_IMC) {
                    let sel = {
                        let _g = global_mutex.acquire()?;
                        exec.execute(c"ioctl_smbus_index", &[u64::from(idx)], &mut [])
                    };
                    if let Err(e) = sel {
                        tracing::warn!("PawnIO SkylakeIMC index {idx} select failed: {e}");
                    } else {
                        buses.push(build_bus(
                            exec,
                            Arc::clone(&global_mutex),
                            &format!("SkylakeIMC_{idx}"),
                            idx,
                        ));
                    }
                }
            }

            if buses.is_empty() {
                if let Some(err) = first_permission_err {
                    return Err(err);
                }
            }

            tracing::debug!(
                bus_count = buses.len(),
                elapsed_ms = enum_t0.elapsed().as_secs_f64() * 1000.0,
                "PawnIO SMBus enumerate finished"
            );
            st.buses = buses.clone();
            st.enumerated = true;
            Ok(buses)
        }
    }
}

/// CPU package temperature through PawnIO (read-only; needs PawnIO installed and Administrator).
pub struct PawnioCpuTemp {
    inner: win::CpuTemp,
}

impl PawnioCpuTemp {
    pub fn open() -> Result<Self> {
        Ok(Self {
            inner: win::CpuTemp::open()?,
        })
    }

    /// Short description of the register that is read.
    pub fn name(&self) -> &'static str {
        self.inner.name()
    }

    pub fn read_celsius(&self) -> Result<f32> {
        self.inner.read_celsius()
    }
}

/// The motherboard's fans (needs PawnIO installed and Administrator).
pub fn open_fan_controller() -> Result<Box<dyn crate::superio::FanController>> {
    win::open_fans(&crate::read_board_info())
}

/// What is in the Super-IO slots, whether we support it or not.
pub fn super_io_slots() -> Result<Vec<crate::superio::SlotReport>> {
    win::slots()
}

/// SMBus backend backed by PawnIO (`PawnIOLib.dll` + signed SMBus bytecode modules).
pub struct PawnioSmbusBackend {
    inner: win::PawnioBackend,
}

impl PawnioSmbusBackend {
    pub fn new() -> Self {
        Self {
            inner: win::PawnioBackend::new(),
        }
    }
}

impl Default for PawnioSmbusBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl SmbusBackend for PawnioSmbusBackend {
    fn name(&self) -> &'static str {
        "pawnio-smbus"
    }

    fn enumerate(&self) -> Result<Vec<Arc<dyn SmbusBus>>> {
        self.inner.enumerate()
    }

    fn release(&self) {
        self.inner.release();
    }
}

#[cfg(test)]
mod tests {
    use super::win::parse_sleep_mode;

    #[test]
    fn sleep_mode_defaults_to_alwaysbusy_and_validates_override() {
        assert_eq!(parse_sleep_mode(None), 0);
        assert_eq!(parse_sleep_mode(Some("")), 0);
        assert_eq!(parse_sleep_mode(Some("0")), 0);
        assert_eq!(parse_sleep_mode(Some(" 1 ")), 1);
        assert_eq!(parse_sleep_mode(Some("2")), 2);
        assert_eq!(parse_sleep_mode(Some("3")), 0);
        assert_eq!(parse_sleep_mode(Some("fast")), 0);
    }
}
