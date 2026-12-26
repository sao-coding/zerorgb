//! Windows desktop [`DisplayPowerWatcher`] and [`SessionLockWatcher`] delegating to
//! `zerorgb_service`.

use std::sync::Arc;
use zerorgb_service::{
    DisplayPowerWatcher, SessionLockWatcher, SystemDisplayPowerWatcher, SystemSessionLockWatcher,
};

#[derive(Default)]
pub struct DesktopDisplayPowerWatcher(SystemDisplayPowerWatcher);

impl DisplayPowerWatcher for DesktopDisplayPowerWatcher {
    fn is_available(&self) -> bool {
        self.0.is_available()
    }

    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>) {
        self.0.set_enabled(enabled, on_change);
    }
}

#[derive(Default)]
pub struct DesktopSessionLockWatcher(SystemSessionLockWatcher);

impl SessionLockWatcher for DesktopSessionLockWatcher {
    fn is_available(&self) -> bool {
        self.0.is_available()
    }

    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>) {
        self.0.set_enabled(enabled, on_change);
    }
}
