//! NVIDIA GPUs through a dynamically loaded `nvml.dll` (no SDK needed at build time).
//! Without NVIDIA driver / card the source is simply empty.
//!
//! Keys: `gpu<N>:temp` (°C), `gpu<N>:load` (%), `gpu<N>:fan` (%), `gpu<N>:power` (W).

use libloading::Library;
use std::collections::HashSet;
use std::ffi::c_void;
use std::time::Instant;
use zerorgb_core::sensor::{SensorReading, SensorSnapshot, SensorSource, SensorUnit};

type Device = *mut c_void;
type FnInit = unsafe extern "C" fn() -> i32;
type FnCount = unsafe extern "C" fn(*mut u32) -> i32;
type FnHandle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type FnU32 = unsafe extern "C" fn(Device, *mut u32) -> i32;
type FnTemp = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type FnUtil = unsafe extern "C" fn(Device, *mut Utilization) -> i32;
type FnShutdown = unsafe extern "C" fn() -> i32;

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

pub(crate) struct NvmlApi {
    // Keeps the code of the pointers below mapped.
    _lib: Library,
    temp: FnTemp,
    util: Option<FnUtil>,
    fan: Option<FnU32>,
    power: Option<FnU32>,
    shutdown: Option<FnShutdown>,
    devices: Vec<Device>,
}

// SAFETY: NVML is thread-safe; the handles are only used from the polling thread anyway.
unsafe impl Send for NvmlApi {}

impl Drop for NvmlApi {
    fn drop(&mut self) {
        if let Some(f) = self.shutdown {
            // SAFETY: library is still loaded (`_lib` drops after this).
            unsafe { f() };
        }
    }
}

impl NvmlApi {
    pub(crate) fn load() -> Option<Self> {
        let lib = load_nvml_library()?;
        // SAFETY: symbol signatures match NVML's C API.
        unsafe {
            let init: FnInit = *lib.get(b"nvmlInit_v2\0").ok()?;
            let count: FnCount = *lib.get(b"nvmlDeviceGetCount_v2\0").ok()?;
            let handle: FnHandle = *lib.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
            let temp: FnTemp = *lib.get(b"nvmlDeviceGetTemperature\0").ok()?;
            let util = lib
                .get::<FnUtil>(b"nvmlDeviceGetUtilizationRates\0")
                .ok()
                .map(|s| *s);
            let fan = lib
                .get::<FnU32>(b"nvmlDeviceGetFanSpeed\0")
                .ok()
                .map(|s| *s);
            let power = lib
                .get::<FnU32>(b"nvmlDeviceGetPowerUsage\0")
                .ok()
                .map(|s| *s);
            let shutdown = lib.get::<FnShutdown>(b"nvmlShutdown\0").ok().map(|s| *s);
            if init() != 0 {
                return None;
            }
            let mut api = Self {
                _lib: lib,
                temp,
                util,
                fan,
                power,
                shutdown,
                devices: vec![],
            };
            let mut n = 0u32;
            if count(&raw mut n) == 0 {
                for i in 0..n.min(16) {
                    let mut d: Device = std::ptr::null_mut();
                    if handle(i, &raw mut d) == 0 && !d.is_null() {
                        api.devices.push(d);
                    }
                }
            }
            // Dropping `api` with no devices calls nvmlShutdown, which is what we want.
            (!api.devices.is_empty()).then_some(api)
        }
    }

    pub(crate) fn gpu_count(&self) -> usize {
        self.devices.len()
    }

    pub(crate) fn poll(&self, out: &mut SensorSnapshot) {
        let at = Instant::now();
        let mut put = |i: usize, what: &str, value: f32, unit| {
            out.readings
                .insert(gpu_key(i, what), SensorReading { value, unit, at });
        };
        for (i, &d) in self.devices.iter().enumerate() {
            let mut v = 0u32;
            // SAFETY (all calls): valid handle from NVML and valid out pointers.
            if unsafe { (self.temp)(d, 0, &raw mut v) } == 0 {
                put(i, "temp", v as f32, SensorUnit::Celsius);
            }
            if let Some(f) = self.util {
                let mut u = Utilization::default();
                if unsafe { f(d, &raw mut u) } == 0 {
                    put(i, "load", u.gpu as f32, SensorUnit::Percent);
                }
            }
            if let Some(f) = self.fan {
                if unsafe { f(d, &raw mut v) } == 0 {
                    put(i, "fan", v as f32, SensorUnit::Percent);
                }
            }
            if let Some(f) = self.power {
                if unsafe { f(d, &raw mut v) } == 0 {
                    put(i, "power", v as f32 / 1000.0, SensorUnit::Watts);
                }
            }
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn poll_power_only(&self, out: &mut SensorSnapshot, wanted: &HashSet<String>) {
        let Some(f) = self.power else { return };
        let at = Instant::now();
        for (i, &d) in self.devices.iter().enumerate() {
            let key = gpu_key(i, "power");
            if !wanted.contains(&key) {
                continue;
            }
            let mut v = 0u32;
            // SAFETY: valid handle from NVML and valid out pointer.
            if unsafe { f(d, &raw mut v) } == 0 {
                out.readings.insert(
                    key,
                    SensorReading {
                        value: v as f32 / 1000.0,
                        unit: SensorUnit::Watts,
                        at,
                    },
                );
            }
        }
    }
}

pub(crate) fn gpu_key(index: usize, what: &str) -> String {
    format!("gpu{index}:{what}")
}

pub(crate) fn gpu_label(key: &str) -> String {
    let Some((gpu, what)) = key.split_once(':') else {
        return key.to_owned();
    };
    let n = gpu.trim_start_matches("gpu");
    let what = match what {
        "temp" => "temperature",
        "load" => "load",
        "fan" => "fan",
        "power" => "power",
        o => o,
    };
    format!("GPU {n} {what}")
}

pub struct NvmlSource {
    api: Option<NvmlApi>,
    tried: bool,
}

impl NvmlSource {
    pub fn new() -> Self {
        Self {
            api: None,
            tried: false,
        }
    }
}

impl Default for NvmlSource {
    fn default() -> Self {
        Self::new()
    }
}

impl SensorSource for NvmlSource {
    fn id(&self) -> &'static str {
        "nvml"
    }

    fn label(&self, key: &str) -> String {
        gpu_label(key)
    }

    fn poll(&mut self, out: &mut SensorSnapshot) {
        if !self.tried {
            self.tried = true;
            self.api = NvmlApi::load();
            if let Some(a) = &self.api {
                tracing::info!("NVML: {} GPU(s)", a.gpu_count());
            }
        }
        let Some(api) = &self.api else { return };
        api.poll(out);
    }
}

#[cfg(not(windows))]
fn load_nvml_library() -> Option<Library> {
    // SAFETY: loading NVIDIA's own library; its initializers are benign.
    unsafe { Library::new("libnvidia-ml.so.1") }.ok()
}

#[cfg(windows)]
fn load_nvml_library() -> Option<Library> {
    // Prefer the DriverStore NVML implementation over System32\nvml.dll: NVIDIA's System32 stub
    // pins itself on nvmlInit_v2(), preventing FreeLibrary from ever unmapping NVML.
    let mut candidates = Vec::new();
    if let Some(p) = active_driver_nvml_path() {
        candidates.push(p);
    }
    candidates.push(std::path::PathBuf::from(
        r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
    ));
    candidates.push(std::path::PathBuf::from("nvml.dll"));
    candidates
        .into_iter()
        // SAFETY: loading NVIDIA's own library; its initializers are benign.
        .find_map(|p| unsafe { Library::new(p) }.ok())
}

#[cfg(any(windows, test))]
fn resolve_nvlddmkm_nvml_path(
    image_path: &str,
    system_root: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    let trimmed = image_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let resolved = if let Some(rest) = trimmed
        .strip_prefix(r"\SystemRoot\")
        .or_else(|| trimmed.strip_prefix(r"\systemroot\"))
        .or_else(|| {
            (trimmed.len() > 12 && trimmed[..12].eq_ignore_ascii_case(r"\SystemRoot\"))
                .then(|| &trimmed[12..])
        }) {
        let root = system_root
            .filter(|s| !s.is_empty())
            .map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), Into::into);
        root.join(rest)
    } else if let Some(rest) = trimmed.strip_prefix(r"\??\") {
        std::path::PathBuf::from(rest)
    } else {
        std::path::PathBuf::from(trimmed)
    };
    Some(resolved.parent()?.join("nvml.dll"))
}

#[cfg(windows)]
fn active_driver_nvml_path() -> Option<std::path::PathBuf> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut u16,
            pcb_data: *mut u32,
        ) -> i32;
    }
    const HKEY_LOCAL_MACHINE: isize = -2_147_483_646;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_RT_REG_EXPAND_SZ: u32 = 0x0000_0004;
    const RRF_NOEXPAND: u32 = 0x1000_0000;

    let subkey: Vec<u16> = "SYSTEM\\CurrentControlSet\\Services\\nvlddmkm\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "ImagePath\0".encode_utf16().collect();
    let mut buf = [0u16; 512];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: valid HKEY, NUL-terminated UTF-16 strings, and valid output buffer length in bytes.
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            &raw mut bytes,
        )
    };
    if rc != 0 {
        return None;
    }
    let words = (bytes as usize / 2).min(buf.len());
    let raw = String::from_utf16_lossy(&buf[..words])
        .trim_end_matches('\0')
        .to_owned();
    let candidate = resolve_nvlddmkm_nvml_path(&raw, std::env::var_os("SystemRoot").as_deref())?;
    candidate.is_file().then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_nvlddmkm_driverstore_nvml_path() {
        let p = resolve_nvlddmkm_nvml_path(
            r"\SystemRoot\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_abc\nvlddmkm.sys",
            Some(std::ffi::OsStr::new(r"C:\Windows")),
        )
        .unwrap();
        assert_eq!(
            p,
            std::path::PathBuf::from(
                r"C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_abc\nvml.dll"
            )
        );
        assert!(resolve_nvlddmkm_nvml_path("", None).is_none());
    }
}
