//! NVIDIA GPUs on Windows through `nvapi64.dll` via `nvapi_QueryInterface`, falling back to
//! NVML only when NvAPI is unavailable, yields no GPUs, or fails to read sensors.
//!
//! Temp (`gpu<N>:temp`), load (`gpu<N>:load`), and fan (`gpu<N>:fan`) always come from NvAPI.
//! Power (`gpu<N>:power` in Watts) is loaded on demand from NVML only while an active consumer
//! references a `gpu*:power` key, and unloaded after 30 s without consumers.

use std::collections::HashSet;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use libloading::Library;
use zerorgb_core::sensor::{SensorKey, SensorSnapshot, SensorSource};
use zerorgb_core::sensor::{SensorReading, SensorUnit};

use super::nvml::{gpu_key, gpu_label, NvmlApi};

#[cfg(target_pointer_width = "64")]
const LIBRARY: &str = "nvapi64.dll";
#[cfg(target_pointer_width = "32")]
const LIBRARY: &str = "nvapi.dll";

// NvAPI interface ids (public SDK `nvapi_interface.h` + `ClientFanCoolersGetStatus`).
const ID_INITIALIZE: u32 = 0x0150_E828;
const ID_UNLOAD: u32 = 0xD22B_DD7E;
const ID_ENUM_PHYSICAL_GPUS: u32 = 0xE5AC_921F;
const ID_GET_THERMAL_SETTINGS: u32 = 0xE364_0A56;
const ID_GET_DYNAMIC_PSTATES_INFO_EX: u32 = 0x60DE_D2ED;
const ID_CLIENT_FAN_COOLERS_GET_STATUS: u32 = 0x35AE_D5E8;
const ID_GET_COOLER_SETTINGS: u32 = 0xDA14_1340;

const NVAPI_MAX_PHYSICAL_GPUS: usize = 64;
const NVAPI_MAX_THERMAL_SENSORS_PER_GPU: usize = 3;
const NVAPI_THERMAL_TARGET_GPU: i32 = 1;
const NVAPI_THERMAL_TARGET_ALL: u32 = 15;
const NVAPI_MAX_GPU_UTILIZATIONS: usize = 8;
const NVAPI_UTILIZATION_DOMAIN_GPU: usize = 0;
const NVAPI_MAX_FAN_COOLERS_STATUS_ITEMS: usize = 32;
const NVAPI_MAX_COOLERS_PER_GPU: usize = 20;
const NVAPI_COOLER_TARGET_ALL: u32 = 7;

/// Consecutive failed polls after a working poll before falling back to NVML.
const MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// Grace period before unloading on-demand NVML once no `gpu*:power` consumer remains.
pub(crate) const POWER_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Retry backoff if `NvmlApi::load()` fails while a consumer wants `gpu*:power`.
const POWER_LOAD_RETRY: Duration = Duration::from_secs(30);

pub(crate) fn is_gpu_power_key(key: &str) -> bool {
    let Some(rest) = key
        .strip_prefix("gpu")
        .and_then(|s| s.strip_suffix(":power"))
    else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PowerAction {
    None,
    LoadAndPoll,
    PollExisting,
    Unload,
}

pub(crate) fn decide_power_action(
    gate: &mut DemandGate,
    wanted: bool,
    is_loaded: bool,
    can_retry_load: bool,
    now: Instant,
) -> PowerAction {
    match gate.update(wanted, now) {
        DemandAction::Active => {
            if is_loaded {
                PowerAction::PollExisting
            } else if can_retry_load {
                PowerAction::LoadAndPoll
            } else {
                PowerAction::None
            }
        }
        DemandAction::Unload if is_loaded => PowerAction::Unload,
        DemandAction::Idle | DemandAction::Grace | DemandAction::Unload => PowerAction::None,
    }
}

const fn make_nvapi_version<T>(ver: u32) -> u32 {
    (ver << 16) | (std::mem::size_of::<T>() as u32)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvThermalSensor {
    controller: i32,
    default_min_temp: i32,
    default_max_temp: i32,
    current_temp: i32,
    target: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvGpuThermalSettingsV2 {
    version: u32,
    count: u32,
    sensor: [NvThermalSensor; NVAPI_MAX_THERMAL_SENSORS_PER_GPU],
}

const NV_GPU_THERMAL_SETTINGS_VER2: u32 = make_nvapi_version::<NvGpuThermalSettingsV2>(2);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvGpuUtilization {
    b_is_present: u32,
    percentage: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvGpuDynamicPstatesInfoEx {
    version: u32,
    flags: u32,
    utilization: [NvGpuUtilization; NVAPI_MAX_GPU_UTILIZATIONS],
}

const NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER: u32 = make_nvapi_version::<NvGpuDynamicPstatesInfoEx>(1);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvFanCoolersStatusItem {
    cooler_id: u32,
    current_rpm: u32,
    current_min_level: u32,
    current_max_level: u32,
    current_level: u32,
    reserved: [u32; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvFanCoolersStatus {
    version: u32,
    count: u32,
    reserved: [u64; 4],
    items: [NvFanCoolersStatusItem; NVAPI_MAX_FAN_COOLERS_STATUS_ITEMS],
}

impl Default for NvFanCoolersStatus {
    fn default() -> Self {
        Self {
            version: 0,
            count: 0,
            reserved: [0; 4],
            items: [NvFanCoolersStatusItem::default(); NVAPI_MAX_FAN_COOLERS_STATUS_ITEMS],
        }
    }
}

const NV_FAN_COOLERS_STATUS_VER: u32 = make_nvapi_version::<NvFanCoolersStatus>(1);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvCooler {
    ty: i32,
    controller: i32,
    default_min: i32,
    default_max: i32,
    current_min: i32,
    current_max: i32,
    current_level: i32,
    default_policy: i32,
    current_policy: i32,
    target: i32,
    control_type: i32,
    active: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvCoolerSettings {
    version: u32,
    count: u32,
    cooler: [NvCooler; NVAPI_MAX_COOLERS_PER_GPU],
}

impl Default for NvCoolerSettings {
    fn default() -> Self {
        Self {
            version: 0,
            count: 0,
            cooler: [NvCooler::default(); NVAPI_MAX_COOLERS_PER_GPU],
        }
    }
}

const NV_GPU_COOLER_SETTINGS_VER2: u32 = make_nvapi_version::<NvCoolerSettings>(2);

// Layout checks against NVIDIA's NvAPI ABI (64-bit).
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::{offset_of, size_of};

    assert!(size_of::<NvThermalSensor>() == 20);
    assert!(size_of::<NvGpuThermalSettingsV2>() == 68);
    assert!(NV_GPU_THERMAL_SETTINGS_VER2 == 0x0002_0044);
    assert!(offset_of!(NvGpuThermalSettingsV2, count) == 4);
    assert!(offset_of!(NvGpuThermalSettingsV2, sensor) == 8);
    assert!(offset_of!(NvThermalSensor, current_temp) == 12);
    assert!(offset_of!(NvThermalSensor, target) == 16);

    assert!(size_of::<NvGpuUtilization>() == 8);
    assert!(size_of::<NvGpuDynamicPstatesInfoEx>() == 72);
    assert!(NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER == 0x0001_0048);
    assert!(offset_of!(NvGpuDynamicPstatesInfoEx, flags) == 4);
    assert!(offset_of!(NvGpuDynamicPstatesInfoEx, utilization) == 8);
    assert!(offset_of!(NvGpuUtilization, percentage) == 4);

    assert!(size_of::<NvFanCoolersStatusItem>() == 52);
    assert!(size_of::<NvFanCoolersStatus>() == 1704);
    assert!(NV_FAN_COOLERS_STATUS_VER == 0x0001_06A8);
    assert!(offset_of!(NvFanCoolersStatus, count) == 4);
    assert!(offset_of!(NvFanCoolersStatus, reserved) == 8);
    assert!(offset_of!(NvFanCoolersStatus, items) == 40);
    assert!(offset_of!(NvFanCoolersStatusItem, current_rpm) == 4);
    assert!(offset_of!(NvFanCoolersStatusItem, current_level) == 16);

    assert!(size_of::<NvCooler>() == 48);
    assert!(size_of::<NvCoolerSettings>() == 968);
    assert!(NV_GPU_COOLER_SETTINGS_VER2 == 0x0002_03C8);
    assert!(offset_of!(NvCoolerSettings, count) == 4);
    assert!(offset_of!(NvCoolerSettings, cooler) == 8);
    assert!(offset_of!(NvCooler, current_level) == 24);
};

fn extract_core_temp(settings: &NvGpuThermalSettingsV2) -> Option<f32> {
    let count = (settings.count as usize).min(NVAPI_MAX_THERMAL_SENSORS_PER_GPU);
    settings.sensor[..count]
        .iter()
        .find(|s| s.target == NVAPI_THERMAL_TARGET_GPU)
        .map(|s| s.current_temp as f32)
}

fn extract_gpu_load(pstates: &NvGpuDynamicPstatesInfoEx) -> Option<f32> {
    let u = pstates.utilization[NVAPI_UTILIZATION_DOMAIN_GPU];
    ((u.b_is_present & 1) != 0 && u.percentage <= 100).then_some(u.percentage as f32)
}

fn extract_fan_percent_from_coolers(status: &NvFanCoolersStatus) -> Option<f32> {
    let count = (status.count as usize).min(NVAPI_MAX_FAN_COOLERS_STATUS_ITEMS);
    status.items[..count]
        .first()
        .filter(|item| item.current_level <= 100)
        .map(|item| item.current_level as f32)
}

fn extract_fan_percent_from_settings(settings: &NvCoolerSettings) -> Option<f32> {
    let count = (settings.count as usize).min(NVAPI_MAX_COOLERS_PER_GPU);
    settings.cooler[..count]
        .first()
        .filter(|c| (0..=100).contains(&c.current_level))
        .map(|c| c.current_level as f32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackendChoice {
    NvApi,
    NvmlFallback,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PollAction {
    KeepNvApi,
    FallbackToNvml,
}

/// Decide the initial backend without loading NVML when NvAPI already enumerated GPUs.
pub(crate) fn select_initial_backend<F>(nvapi_gpus: Option<usize>, try_nvml: F) -> BackendChoice
where
    F: FnOnce() -> bool,
{
    match nvapi_gpus {
        Some(n) if n > 0 => BackendChoice::NvApi,
        _ if try_nvml() => BackendChoice::NvmlFallback,
        _ => BackendChoice::Unavailable,
    }
}

/// Decide whether an NvAPI poll outcome should fall back to NVML.
pub(crate) fn decide_on_poll_result(
    any_call_ok: bool,
    ever_succeeded: bool,
    consecutive_failures: u32,
    max_failures: u32,
) -> PollAction {
    if any_call_ok {
        PollAction::KeepNvApi
    } else if !ever_succeeded || consecutive_failures >= max_failures {
        PollAction::FallbackToNvml
    } else {
        PollAction::KeepNvApi
    }
}

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *mut c_void;
type InitializeFn = unsafe extern "C" fn() -> i32;
type UnloadFn = unsafe extern "C" fn() -> i32;
type EnumPhysicalGpusFn = unsafe extern "C" fn(*mut *mut c_void, *mut u32) -> i32;
type GetThermalSettingsFn =
    unsafe extern "C" fn(*mut c_void, u32, *mut NvGpuThermalSettingsV2) -> i32;
type GetDynamicPstatesInfoExFn =
    unsafe extern "C" fn(*mut c_void, *mut NvGpuDynamicPstatesInfoEx) -> i32;
type ClientFanCoolersGetStatusFn =
    unsafe extern "C" fn(*mut c_void, *mut NvFanCoolersStatus) -> i32;
type GetCoolerSettingsFn = unsafe extern "C" fn(*mut c_void, u32, *mut NvCoolerSettings) -> i32;

struct NvApi {
    _lib: Library,
    unload: Option<UnloadFn>,
    get_thermal_settings: GetThermalSettingsFn,
    get_dynamic_pstates: GetDynamicPstatesInfoExFn,
    get_fan_coolers_status: Option<ClientFanCoolersGetStatusFn>,
    get_cooler_settings: Option<GetCoolerSettingsFn>,
    gpus: Vec<*mut c_void>,
}

// SAFETY: handles came from NvAPI_EnumPhysicalGPUs and are only used from the polling thread;
// `Library` stays loaded until after `Drop` calls `NvAPI_Unload`.
unsafe impl Send for NvApi {}

impl Drop for NvApi {
    fn drop(&mut self) {
        if let Some(unload) = self.unload {
            // SAFETY: pairs with the successful `NvAPI_Initialize` in `load`.
            unsafe { unload() };
        }
    }
}

impl NvApi {
    fn load() -> Option<Self> {
        // SAFETY: loading NVIDIA's user-mode driver DLL; DllMain has no preconditions.
        let lib = unsafe { Library::new(LIBRARY) }.ok()?;
        // SAFETY: `nvapi_QueryInterface` has this signature in every NvAPI release.
        let qi: QueryInterfaceFn = unsafe {
            *lib.get::<QueryInterfaceFn>(b"nvapi_QueryInterface\0")
                .ok()?
        };
        let resolve = |id: u32| -> Option<*mut c_void> {
            // SAFETY: `nvapi_QueryInterface` returns null for unknown ids.
            let p = unsafe { qi(id) };
            (!p.is_null()).then_some(p)
        };
        // SAFETY: each pointer is transmuted to the signature documented for its NvAPI id.
        let (
            init,
            unload,
            enum_gpus,
            get_thermal_settings,
            get_dynamic_pstates,
            get_fan_coolers_status,
            get_cooler_settings,
        ) = unsafe {
            (
                std::mem::transmute::<*mut c_void, InitializeFn>(resolve(ID_INITIALIZE)?),
                resolve(ID_UNLOAD).map(|p| std::mem::transmute::<*mut c_void, UnloadFn>(p)),
                std::mem::transmute::<*mut c_void, EnumPhysicalGpusFn>(resolve(
                    ID_ENUM_PHYSICAL_GPUS,
                )?),
                std::mem::transmute::<*mut c_void, GetThermalSettingsFn>(resolve(
                    ID_GET_THERMAL_SETTINGS,
                )?),
                std::mem::transmute::<*mut c_void, GetDynamicPstatesInfoExFn>(resolve(
                    ID_GET_DYNAMIC_PSTATES_INFO_EX,
                )?),
                resolve(ID_CLIENT_FAN_COOLERS_GET_STATUS)
                    .map(|p| std::mem::transmute::<*mut c_void, ClientFanCoolersGetStatusFn>(p)),
                resolve(ID_GET_COOLER_SETTINGS)
                    .map(|p| std::mem::transmute::<*mut c_void, GetCoolerSettingsFn>(p)),
            )
        };
        // SAFETY: no arguments.
        if unsafe { init() } != 0 {
            return None;
        }
        let mut api = Self {
            _lib: lib,
            unload,
            get_thermal_settings,
            get_dynamic_pstates,
            get_fan_coolers_status,
            get_cooler_settings,
            gpus: Vec::new(),
        };
        let mut handles = [std::ptr::null_mut::<c_void>(); NVAPI_MAX_PHYSICAL_GPUS];
        let mut count = 0u32;
        // SAFETY: buffer holds `NVAPI_MAX_PHYSICAL_GPUS` handles as NvAPI requires.
        if unsafe { enum_gpus(handles.as_mut_ptr(), &raw mut count) } == 0 {
            let n = (count as usize).min(NVAPI_MAX_PHYSICAL_GPUS);
            api.gpus
                .extend(handles[..n].iter().copied().filter(|h| !h.is_null()));
        }
        // Dropping `api` with no GPUs calls `NvAPI_Unload`.
        (!api.gpus.is_empty()).then_some(api)
    }

    fn poll(&self, out: &mut SensorSnapshot) -> bool {
        let at = Instant::now();
        let mut any_ok = false;
        let mut put = |i: usize, what: &str, value: f32, unit| {
            out.readings
                .insert(gpu_key(i, what), SensorReading { value, unit, at });
        };

        for (i, &gpu) in self.gpus.iter().enumerate() {
            let mut thermal = NvGpuThermalSettingsV2 {
                version: NV_GPU_THERMAL_SETTINGS_VER2,
                ..Default::default()
            };
            // SAFETY: `gpu` is a valid physical GPU handle and `thermal` is properly versioned.
            if unsafe {
                (self.get_thermal_settings)(gpu, NVAPI_THERMAL_TARGET_ALL, &raw mut thermal)
            } == 0
            {
                any_ok = true;
                if let Some(temp) = extract_core_temp(&thermal) {
                    put(i, "temp", temp, SensorUnit::Celsius);
                }
            }

            let mut pstates = NvGpuDynamicPstatesInfoEx {
                version: NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER,
                ..Default::default()
            };
            // SAFETY: `gpu` is valid and `pstates` is properly versioned.
            if unsafe { (self.get_dynamic_pstates)(gpu, &raw mut pstates) } == 0 {
                any_ok = true;
                if let Some(load) = extract_gpu_load(&pstates) {
                    put(i, "load", load, SensorUnit::Percent);
                }
            }

            if let Some(fan) = self.read_fan_percent(gpu) {
                any_ok = true;
                put(i, "fan", fan, SensorUnit::Percent);
            }
        }
        any_ok
    }

    fn read_fan_percent(&self, gpu: *mut c_void) -> Option<f32> {
        if let Some(f) = self.get_fan_coolers_status {
            let mut status = NvFanCoolersStatus {
                version: NV_FAN_COOLERS_STATUS_VER,
                ..Default::default()
            };
            // SAFETY: `gpu` is valid and `status` is properly versioned.
            if unsafe { f(gpu, &raw mut status) } == 0 {
                if let Some(pct) = extract_fan_percent_from_coolers(&status) {
                    return Some(pct);
                }
            }
        }
        if let Some(f) = self.get_cooler_settings {
            let mut settings = NvCoolerSettings {
                version: NV_GPU_COOLER_SETTINGS_VER2,
                ..Default::default()
            };
            // SAFETY: `gpu` is valid and `settings` is properly versioned.
            if unsafe { f(gpu, NVAPI_COOLER_TARGET_ALL, &raw mut settings) } == 0 {
                return extract_fan_percent_from_settings(&settings);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DemandAction {
    /// No active consumer and never loaded (or already unloaded).
    Idle,
    /// At least one active consumer right now.
    Active,
    /// No active consumer, still within the idle grace window.
    Grace,
    /// Grace window elapsed without any consumer: unload now.
    Unload,
}

/// Tracks whether an expensive optional backend should be loaded, kept warm during a short
/// grace window, or unloaded once no consumer has needed it for `idle_timeout`.
#[derive(Debug, Clone)]
pub(crate) struct DemandGate {
    idle_timeout: Duration,
    last_wanted: Option<Instant>,
}

impl DemandGate {
    pub(crate) fn new(idle_timeout: Duration) -> Self {
        Self {
            idle_timeout,
            last_wanted: None,
        }
    }

    pub(crate) fn update(&mut self, wanted: bool, now: Instant) -> DemandAction {
        if wanted {
            self.last_wanted = Some(now);
            return DemandAction::Active;
        }
        let Some(t) = self.last_wanted else {
            return DemandAction::Idle;
        };
        if now.saturating_duration_since(t) >= self.idle_timeout {
            self.last_wanted = None;
            DemandAction::Unload
        } else {
            DemandAction::Grace
        }
    }
}

/// Poll only the wanted `gpu<N>:power` keys from an on-demand NVML instance.
fn poll_nvml_power(nvml: &NvmlApi, out: &mut SensorSnapshot, wanted: &HashSet<SensorKey>) {
    let at = Instant::now();
    for i in 0..nvml.gpu_count() {
        let key = gpu_key(i, "power");
        if !wanted.contains(&key) {
            continue;
        }
        if let Some(value) = nvml.power_watts(i) {
            out.readings.insert(
                key,
                SensorReading {
                    value,
                    unit: SensorUnit::Watts,
                    at,
                },
            );
        }
    }
}

enum Backend {
    Uninitialized,
    NvApi {
        api: NvApi,
        ever_succeeded: bool,
        consecutive_failures: u32,
    },
    Nvml(NvmlApi),
    Unavailable,
}

pub use self::NvapiSource as GpuSource;

pub struct NvapiSource {
    backend: Backend,
    wanted_power_keys: HashSet<SensorKey>,
    power_demand: DemandGate,
    power_nvml: Option<NvmlApi>,
    next_power_load_try: Option<Instant>,
}

impl NvapiSource {
    pub fn new() -> Self {
        Self {
            backend: Backend::Uninitialized,
            wanted_power_keys: HashSet::new(),
            power_demand: DemandGate::new(POWER_IDLE_TIMEOUT),
            power_nvml: None,
            next_power_load_try: None,
        }
    }

    fn init_backend(&mut self) {
        {
            let nvapi = NvApi::load();
            let nvapi_gpus = nvapi.as_ref().map(|a| a.gpus.len());
            let mut nvml = None;
            match select_initial_backend(nvapi_gpus, || {
                nvml = NvmlApi::load();
                nvml.is_some()
            }) {
                BackendChoice::NvApi => {
                    let api = nvapi.expect("NvAPI loaded when BackendChoice::NvApi");
                    tracing::info!("NVIDIA sensors via NvAPI: {} GPU(s)", api.gpus.len());
                    self.backend = Backend::NvApi {
                        api,
                        ever_succeeded: false,
                        consecutive_failures: 0,
                    };
                }
                BackendChoice::NvmlFallback => {
                    let api = nvml.expect("NVML loaded when BackendChoice::NvmlFallback");
                    tracing::info!(
                        "NVIDIA sensors via NVML fallback: {} GPU(s)",
                        api.gpu_count()
                    );
                    self.backend = Backend::Nvml(api);
                }
                BackendChoice::Unavailable => {
                    self.backend = Backend::Unavailable;
                }
            }
        }
    }

    fn poll_power_on_demand(&mut self, out: &mut SensorSnapshot, now: Instant) {
        let wanted = !self.wanted_power_keys.is_empty();
        let can_retry = self.next_power_load_try.is_none_or(|t| now >= t);
        match decide_power_action(
            &mut self.power_demand,
            wanted,
            self.power_nvml.is_some(),
            can_retry,
            now,
        ) {
            PowerAction::None => {
                if !wanted && self.power_nvml.is_none() {
                    self.next_power_load_try = None;
                }
            }
            PowerAction::LoadAndPoll => {
                if let Some(nvml) = NvmlApi::load() {
                    tracing::info!(
                        "NVML loaded on demand for gpu*:power ({} GPU(s))",
                        nvml.gpu_count()
                    );
                    poll_nvml_power(&nvml, out, &self.wanted_power_keys);
                    self.power_nvml = Some(nvml);
                    self.next_power_load_try = None;
                } else {
                    tracing::debug!("NVML unavailable for on-demand gpu*:power");
                    self.next_power_load_try = Some(now + POWER_LOAD_RETRY);
                }
            }
            PowerAction::PollExisting => {
                if let Some(nvml) = &self.power_nvml {
                    poll_nvml_power(nvml, out, &self.wanted_power_keys);
                }
            }
            PowerAction::Unload => {
                if self.power_nvml.take().is_some() {
                    self.next_power_load_try = None;
                    tracing::info!(
                        "NVML unloaded after {}s without gpu*:power consumers",
                        POWER_IDLE_TIMEOUT.as_secs()
                    );
                }
            }
        }
    }

    fn poll_at(&mut self, out: &mut SensorSnapshot, now: Instant) {
        if matches!(self.backend, Backend::Uninitialized) {
            self.init_backend();
        }
        match &mut self.backend {
            Backend::Uninitialized | Backend::Unavailable => {}
            Backend::Nvml(api) => api.poll(out),
            Backend::NvApi {
                api,
                ever_succeeded,
                consecutive_failures,
            } => {
                let any_ok = api.poll(out);
                if any_ok {
                    *ever_succeeded = true;
                    *consecutive_failures = 0;
                    self.poll_power_on_demand(out, now);
                    return;
                }
                *consecutive_failures += 1;
                if decide_on_poll_result(
                    false,
                    *ever_succeeded,
                    *consecutive_failures,
                    MAX_CONSECUTIVE_FAILURES,
                ) == PollAction::FallbackToNvml
                {
                    tracing::warn!("NvAPI sensor polling failed; falling back to NVML");
                    self.power_nvml = None;
                    self.power_demand = DemandGate::new(POWER_IDLE_TIMEOUT);
                    if let Some(nvml) = NvmlApi::load() {
                        tracing::info!(
                            "NVIDIA sensors via NVML fallback: {} GPU(s)",
                            nvml.gpu_count()
                        );
                        nvml.poll(out);
                        self.backend = Backend::Nvml(nvml);
                    } else {
                        self.backend = Backend::Unavailable;
                    }
                } else {
                    self.poll_power_on_demand(out, now);
                }
            }
        }
    }
}

impl Default for NvapiSource {
    fn default() -> Self {
        Self::new()
    }
}

impl SensorSource for NvapiSource {
    fn id(&self) -> &'static str {
        "nvml"
    }

    fn label(&self, key: &str) -> String {
        gpu_label(key)
    }

    fn optional_keys(&self) -> Vec<SensorKey> {
        match &self.backend {
            Backend::NvApi { api, .. } => {
                (0..api.gpus.len()).map(|i| gpu_key(i, "power")).collect()
            }
            _ => Vec::new(),
        }
    }

    fn set_wanted_keys(&mut self, wanted: &HashSet<SensorKey>) {
        self.wanted_power_keys = wanted
            .iter()
            .filter(|k| is_gpu_power_key(k))
            .cloned()
            .collect();
    }

    fn poll(&mut self, out: &mut SensorSnapshot) {
        self.poll_at(out, Instant::now());
    }
}

pub(super) fn load_nvml_library() -> Option<Library> {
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
    use std::mem::{offset_of, size_of};

    #[test]
    fn struct_layouts_and_versions() {
        assert_eq!(size_of::<NvThermalSensor>(), 20);
        assert_eq!(size_of::<NvGpuThermalSettingsV2>(), 68);
        assert_eq!(NV_GPU_THERMAL_SETTINGS_VER2, 0x0002_0044);
        assert_eq!(offset_of!(NvGpuThermalSettingsV2, version), 0);
        assert_eq!(offset_of!(NvGpuThermalSettingsV2, count), 4);
        assert_eq!(offset_of!(NvGpuThermalSettingsV2, sensor), 8);
        assert_eq!(offset_of!(NvThermalSensor, current_temp), 12);
        assert_eq!(offset_of!(NvThermalSensor, target), 16);

        assert_eq!(size_of::<NvGpuUtilization>(), 8);
        assert_eq!(size_of::<NvGpuDynamicPstatesInfoEx>(), 72);
        assert_eq!(NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER, 0x0001_0048);
        assert_eq!(offset_of!(NvGpuDynamicPstatesInfoEx, version), 0);
        assert_eq!(offset_of!(NvGpuDynamicPstatesInfoEx, flags), 4);
        assert_eq!(offset_of!(NvGpuDynamicPstatesInfoEx, utilization), 8);
        assert_eq!(offset_of!(NvGpuUtilization, b_is_present), 0);
        assert_eq!(offset_of!(NvGpuUtilization, percentage), 4);

        assert_eq!(size_of::<NvFanCoolersStatusItem>(), 52);
        assert_eq!(size_of::<NvFanCoolersStatus>(), 1704);
        assert_eq!(NV_FAN_COOLERS_STATUS_VER, 0x0001_06A8);
        assert_eq!(offset_of!(NvFanCoolersStatus, version), 0);
        assert_eq!(offset_of!(NvFanCoolersStatus, count), 4);
        assert_eq!(offset_of!(NvFanCoolersStatus, reserved), 8);
        assert_eq!(offset_of!(NvFanCoolersStatus, items), 40);
        assert_eq!(offset_of!(NvFanCoolersStatusItem, cooler_id), 0);
        assert_eq!(offset_of!(NvFanCoolersStatusItem, current_rpm), 4);
        assert_eq!(offset_of!(NvFanCoolersStatusItem, current_level), 16);

        assert_eq!(size_of::<NvCooler>(), 48);
        assert_eq!(size_of::<NvCoolerSettings>(), 968);
        assert_eq!(NV_GPU_COOLER_SETTINGS_VER2, 0x0002_03C8);
        assert_eq!(offset_of!(NvCoolerSettings, version), 0);
        assert_eq!(offset_of!(NvCoolerSettings, count), 4);
        assert_eq!(offset_of!(NvCoolerSettings, cooler), 8);
        assert_eq!(offset_of!(NvCooler, current_level), 24);
    }

    #[test]
    fn key_and_label_mapping_matches_nvml() {
        let src = NvapiSource::new();
        assert_eq!(src.id(), "nvml");
        assert_eq!(gpu_key(0, "temp"), "gpu0:temp");
        assert_eq!(gpu_key(1, "load"), "gpu1:load");
        assert_eq!(gpu_key(0, "fan"), "gpu0:fan");

        assert_eq!(src.label("gpu0:temp"), "GPU 0 temperature");
        assert_eq!(src.label("gpu1:load"), "GPU 1 load");
        assert_eq!(src.label("gpu0:fan"), "GPU 0 fan");
        assert_eq!(src.label("gpu0:power"), "GPU 0 power");
        assert_eq!(src.label("gpu2:custom"), "GPU 2 custom");
        assert_eq!(src.label("unscoped"), "unscoped");
    }

    #[test]
    fn extracts_core_temp_load_and_fan() {
        let mut th = NvGpuThermalSettingsV2 {
            version: NV_GPU_THERMAL_SETTINGS_VER2,
            count: 2,
            ..Default::default()
        };
        th.sensor[0].target = 2; // memory
        th.sensor[0].current_temp = 68;
        th.sensor[1].target = NVAPI_THERMAL_TARGET_GPU;
        th.sensor[1].current_temp = 47;
        assert_eq!(extract_core_temp(&th), Some(47.0));

        th.count = 1;
        assert_eq!(extract_core_temp(&th), None);

        let mut ps = NvGpuDynamicPstatesInfoEx {
            version: NV_GPU_DYNAMIC_PSTATES_INFO_EX_VER,
            ..Default::default()
        };
        assert_eq!(extract_gpu_load(&ps), None);
        ps.utilization[0] = NvGpuUtilization {
            b_is_present: 1,
            percentage: 83,
        };
        assert_eq!(extract_gpu_load(&ps), Some(83.0));
        ps.utilization[0].percentage = 101;
        assert_eq!(extract_gpu_load(&ps), None);

        let mut fs = NvFanCoolersStatus {
            version: NV_FAN_COOLERS_STATUS_VER,
            count: 1,
            ..Default::default()
        };
        fs.items[0].current_rpm = 1450;
        fs.items[0].current_level = 42;
        assert_eq!(extract_fan_percent_from_coolers(&fs), Some(42.0));
        fs.items[0].current_level = 101;
        assert_eq!(extract_fan_percent_from_coolers(&fs), None);

        let mut cs = NvCoolerSettings {
            version: NV_GPU_COOLER_SETTINGS_VER2,
            count: 1,
            ..Default::default()
        };
        cs.cooler[0].current_level = 55;
        assert_eq!(extract_fan_percent_from_settings(&cs), Some(55.0));
        cs.cooler[0].current_level = -1;
        assert_eq!(extract_fan_percent_from_settings(&cs), None);
    }

    #[test]
    fn fallback_decision_never_probes_nvml_when_nvapi_has_gpus() {
        let mut nvml_probed = false;
        let choice = select_initial_backend(Some(1), || {
            nvml_probed = true;
            true
        });
        assert_eq!(choice, BackendChoice::NvApi);
        assert!(!nvml_probed, "NVML must not be loaded when NvAPI succeeds");

        assert_eq!(
            select_initial_backend(Some(0), || true),
            BackendChoice::NvmlFallback
        );
        assert_eq!(
            select_initial_backend(None, || true),
            BackendChoice::NvmlFallback
        );
        assert_eq!(
            select_initial_backend(None, || false),
            BackendChoice::Unavailable
        );
    }

    #[test]
    fn poll_failure_triggers_fallback() {
        assert_eq!(
            decide_on_poll_result(true, false, 0, MAX_CONSECUTIVE_FAILURES),
            PollAction::KeepNvApi
        );
        // Immediate fallback if NvAPI fails on the very first poll.
        assert_eq!(
            decide_on_poll_result(false, false, 1, MAX_CONSECUTIVE_FAILURES),
            PollAction::FallbackToNvml
        );
        // Tolerate transient failures after NvAPI has succeeded before falling back.
        assert_eq!(
            decide_on_poll_result(false, true, 1, MAX_CONSECUTIVE_FAILURES),
            PollAction::KeepNvApi
        );
        assert_eq!(
            decide_on_poll_result(false, true, 2, MAX_CONSECUTIVE_FAILURES),
            PollAction::KeepNvApi
        );
        assert_eq!(
            decide_on_poll_result(false, true, 3, MAX_CONSECUTIVE_FAILURES),
            PollAction::FallbackToNvml
        );
    }

    #[test]
    #[ignore = "requires an NVIDIA GPU with nvapi64.dll"]
    fn live_nvapi_reads_without_loading_nvml() {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetModuleHandleA(module_name: *const std::ffi::c_char) -> *mut c_void;
        }

        let mut src = NvapiSource::new();
        let mut snap = SensorSnapshot::default();
        src.poll(&mut snap);

        // SAFETY: passing a NUL-terminated static C string.
        let nvml_loaded = unsafe { GetModuleHandleA(c"nvml.dll".as_ptr()) };
        assert!(
            nvml_loaded.is_null(),
            "nvml.dll must not be loaded when NvAPI succeeds"
        );

        let temp = snap.readings.get("gpu0:temp").expect("gpu0:temp missing");
        let load = snap.readings.get("gpu0:load").expect("gpu0:load missing");
        let fan = snap.readings.get("gpu0:fan").expect("gpu0:fan missing");
        assert_eq!(temp.unit, SensorUnit::Celsius);
        assert_eq!(load.unit, SensorUnit::Percent);
        assert_eq!(fan.unit, SensorUnit::Percent);
        assert!(!snap.readings.contains_key("gpu0:power"));
        println!(
            "NvAPI live readings: temp={}C, load={}%, fan={}%",
            temp.value, load.value, fan.value
        );
    }

    #[test]
    fn gpu_power_key_filter_and_load_unload_decision() {
        assert!(is_gpu_power_key("gpu0:power"));
        assert!(is_gpu_power_key("gpu12:power"));
        assert!(!is_gpu_power_key("gpu0:temp"));
        assert!(!is_gpu_power_key("gpu:power"));
        assert!(!is_gpu_power_key("system:cpu.power"));

        let mut gate = DemandGate::new(POWER_IDLE_TIMEOUT);
        let t0 = Instant::now();

        // Startup without consumers: never load.
        assert_eq!(
            decide_power_action(&mut gate, false, false, true, t0),
            PowerAction::None
        );

        // Consumer appears: load and poll.
        assert_eq!(
            decide_power_action(&mut gate, true, false, true, t0 + Duration::from_secs(1)),
            PowerAction::LoadAndPoll
        );

        // Consumer stays active while loaded: poll existing.
        assert_eq!(
            decide_power_action(&mut gate, true, true, true, t0 + Duration::from_secs(2)),
            PowerAction::PollExisting
        );

        // Consumer disappears: stay loaded during the 30 s grace window.
        assert_eq!(
            decide_power_action(&mut gate, false, true, true, t0 + Duration::from_secs(3)),
            PowerAction::None
        );
        assert_eq!(
            decide_power_action(&mut gate, false, true, true, t0 + Duration::from_secs(31)),
            PowerAction::None
        );

        // Consumer returns inside the grace window: reuse loaded handle without reloading.
        assert_eq!(
            decide_power_action(&mut gate, true, true, true, t0 + Duration::from_secs(31)),
            PowerAction::PollExisting
        );

        // Consumer disappears again for >= 30 s: unload.
        assert_eq!(
            decide_power_action(&mut gate, false, true, true, t0 + Duration::from_secs(32)),
            PowerAction::None
        );
        assert_eq!(
            decide_power_action(&mut gate, false, true, true, t0 + Duration::from_secs(62)),
            PowerAction::Unload
        );

        // Subsequent idle ticks stay unloaded.
        assert_eq!(
            decide_power_action(&mut gate, false, false, true, t0 + Duration::from_secs(63)),
            PowerAction::None
        );

        // Backoff prevents repeated load attempts while failing.
        assert_eq!(
            decide_power_action(&mut gate, true, false, false, t0 + Duration::from_secs(64)),
            PowerAction::None
        );
    }

    #[test]
    #[ignore = "requires an NVIDIA GPU with nvapi64.dll and nvml.dll"]
    fn live_nvml_loads_on_demand_for_power_and_unloads_after_idle() {
        #[repr(C)]
        struct ProcessMemoryCountersEx {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
            private_usage: usize,
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut c_void;
            fn GetModuleHandleA(module_name: *const std::ffi::c_char) -> *mut c_void;
            fn K32GetProcessMemoryInfo(
                process: *mut c_void,
                ppsmem_counters: *mut ProcessMemoryCountersEx,
                cb: u32,
            ) -> i32;
            fn K32EnumProcessModules(
                h_process: *mut c_void,
                lph_module: *mut *mut c_void,
                cb: u32,
                lpcb_needed: *mut u32,
            ) -> i32;
            fn K32GetModuleBaseNameA(
                h_process: *mut c_void,
                h_module: *mut c_void,
                lp_base_name: *mut u8,
                n_size: u32,
            ) -> u32;
        }

        let nvml_handle = || unsafe { GetModuleHandleA(c"nvml.dll".as_ptr()) };
        let module_list_has_nvml = || unsafe {
            let proc = GetCurrentProcess();
            let mut mods = [std::ptr::null_mut::<c_void>(); 512];
            let mut needed = 0u32;
            assert_ne!(
                K32EnumProcessModules(
                    proc,
                    mods.as_mut_ptr(),
                    (mods.len() * std::mem::size_of::<*mut c_void>()) as u32,
                    &raw mut needed,
                ),
                0
            );
            let count = (needed as usize / std::mem::size_of::<*mut c_void>()).min(mods.len());
            mods[..count].iter().any(|&m| {
                let mut buf = [0u8; 260];
                let len =
                    K32GetModuleBaseNameA(proc, m, buf.as_mut_ptr(), buf.len() as u32) as usize;
                std::str::from_utf8(&buf[..len])
                    .is_ok_and(|name| name.eq_ignore_ascii_case("nvml.dll"))
            })
        };
        let private_bytes = || unsafe {
            let mut pmc = std::mem::zeroed::<ProcessMemoryCountersEx>();
            pmc.cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
            assert_ne!(
                K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut pmc, pmc.cb),
                0
            );
            pmc.private_usage
        };

        let mut src = NvapiSource::new();
        let t0 = Instant::now();
        let mut snap = SensorSnapshot::default();
        src.poll_at(&mut snap, t0);
        assert!(
            nvml_handle().is_null(),
            "nvml.dll must stay unloaded initially"
        );
        assert!(
            !module_list_has_nvml(),
            "nvml.dll must not be in module list initially"
        );
        assert!(!snap.readings.contains_key("gpu0:power"));
        assert!(src.optional_keys().contains(&"gpu0:power".to_owned()));
        let base_private = private_bytes();

        // Demand gpu0:power -> nvml.dll loads and produces Watts while temp/load/fan stay on NvAPI.
        let mut wanted = HashSet::new();
        wanted.insert("gpu0:power".to_owned());
        src.set_wanted_keys(&wanted);
        let mut snap2 = SensorSnapshot::default();
        src.poll_at(&mut snap2, t0 + Duration::from_secs(1));
        assert!(
            !nvml_handle().is_null(),
            "nvml.dll should load when gpu0:power is wanted"
        );
        assert!(
            module_list_has_nvml(),
            "nvml.dll must be in module list while wanted"
        );
        let power = snap2
            .readings
            .get("gpu0:power")
            .expect("gpu0:power missing");
        assert_eq!(power.unit, SensorUnit::Watts);
        assert!(power.value > 0.0);
        let loaded_private = private_bytes();

        // Consumer disappears -> stays loaded during grace window, unloads after 30 s.
        src.set_wanted_keys(&HashSet::new());
        let mut snap3 = SensorSnapshot::default();
        src.poll_at(&mut snap3, t0 + Duration::from_secs(10));
        assert!(
            !nvml_handle().is_null(),
            "nvml.dll should remain warm during grace period"
        );
        let mut snap4 = SensorSnapshot::default();
        src.poll_at(&mut snap4, t0 + Duration::from_secs(32));
        assert!(
            nvml_handle().is_null(),
            "nvml.dll must unload after 30 s without consumers"
        );
        assert!(
            !module_list_has_nvml(),
            "nvml.dll must be gone from module list after unload"
        );
        let unloaded_private = private_bytes();
        println!(
            "power={}W | private_bytes: base={} ({:.2} MiB) -> loaded={} ({:.2} MiB, +{:.2} MiB) -> unloaded={} ({:.2} MiB, {:+.2} MiB vs loaded)",
            power.value,
            base_private,
            base_private as f64 / (1024.0 * 1024.0),
            loaded_private,
            loaded_private as f64 / (1024.0 * 1024.0),
            (loaded_private as f64 - base_private as f64) / (1024.0 * 1024.0),
            unloaded_private,
            unloaded_private as f64 / (1024.0 * 1024.0),
            (unloaded_private as f64 - loaded_private as f64) / (1024.0 * 1024.0),
        );
    }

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
