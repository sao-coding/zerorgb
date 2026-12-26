//! Linux reads NVIDIA GPUs through NVML (`libnvidia-ml.so.1`) directly.

use super::nvml::{gpu_label, NvmlApi};
use libloading::Library;
use zerorgb_core::sensor::{SensorSnapshot, SensorSource};

pub use self::NvmlSource as GpuSource;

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

pub(super) fn load_nvml_library() -> Option<Library> {
    // SAFETY: loading NVIDIA's own library; its initializers are benign.
    unsafe { Library::new("libnvidia-ml.so.1") }.ok()
}
