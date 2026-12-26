//! Linux sleep/resume (`logind`) and kernel DRM display power watcher.

mod display;
mod logind;

use std::sync::Arc;
use zerorgb_runtime::Runtime;

pub use display::{connectors_off, drm_available, SystemDisplayPowerWatcher};

pub(super) fn spawn_sleep_listener(rt: Arc<Runtime>) {
    logind::spawn(rt);
}
