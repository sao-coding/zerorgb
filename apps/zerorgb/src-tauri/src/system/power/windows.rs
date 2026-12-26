//! Windows desktop [`DisplayPowerWatcher`] delegating to `zerorgb_service::SystemDisplayPowerWatcher`.

use std::sync::Arc;
use zerorgb_service::{DisplayPowerWatcher, SystemDisplayPowerWatcher};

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
