//! Linux sleep/resume (`logind`), kernel DRM display power watcher, and logind session lock watcher.

#[cfg(feature = "desktop")]
mod desktop;
mod display;
mod lock;
mod logind;

use std::sync::Arc;
use zerorgb_runtime::Runtime;

#[cfg(feature = "desktop")]
pub use desktop::{DesktopDisplayPowerWatcher, DesktopSessionLockWatcher};
pub use display::{connectors_off, drm_available, SystemDisplayPowerWatcher};
pub use lock::SystemSessionLockWatcher;

pub(super) struct SleepListenerGuard;

impl Drop for SleepListenerGuard {
    fn drop(&mut self) {}
}

pub(super) fn spawn_sleep_listener(rt: Arc<Runtime>) -> SleepListenerGuard {
    logind::spawn(rt);
    SleepListenerGuard
}
