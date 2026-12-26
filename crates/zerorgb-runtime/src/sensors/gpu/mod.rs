//! NVIDIA GPU sensors. Windows reads temperature, load and fan through NvAPI and loads NVML
//! only while something wants `gpu<N>:power`; Linux reads everything through NVML.

mod nvml;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

pub use platform::GpuSource;
