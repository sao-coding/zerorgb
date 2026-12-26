//! Linux sleep/resume (`logind`), kernel DRM display power watcher, and logind session lock watcher.

mod display;
mod lock;
mod logind;

use std::sync::Arc;
use zerorgb_runtime::Runtime;

pub use display::{connectors_off, drm_available, SystemDisplayPowerWatcher};
pub use lock::SystemSessionLockWatcher;

pub(super) type SleepListenerGuard = ();

pub(super) fn spawn_sleep_listener(rt: Arc<Runtime>) -> SleepListenerGuard {
    logind::spawn(rt);
}
