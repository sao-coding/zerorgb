//! Host-provided foreground window and display power watcher traits.

use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Status of the optional desktop foreground-window helper (GNOME on Wayland).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForegroundHelper {
    Unneeded,
    Missing,
    /// Installed; the desktop starts it at the next login.
    Relogin,
    Active,
}

/// Handle to a running foreground-window hook; dropping or calling [`ForegroundHook::stop`]
/// terminates the hook.
pub trait ForegroundHook: Send {
    fn stop(self: Box<Self>);
}

/// Watches foreground window/process changes for auto-profile switching.
pub trait ForegroundWatcher: Send + Sync {
    /// Start watching foreground window/process changes, sending `Option<String>` executable
    /// names on `tx`. Returning `None` disables hooking (e.g. headless mode).
    fn start(&self, tx: mpsc::UnboundedSender<Option<String>>) -> Option<Box<dyn ForegroundHook>>;

    /// List unique running process executable names for the rule-picker UI.
    fn list_processes(&self) -> Vec<String>;

    /// Status of the desktop foreground helper (if any).
    fn helper_status(&self) -> Pin<Box<dyn Future<Output = ForegroundHelper> + Send + '_>> {
        Box::pin(async { ForegroundHelper::Unneeded })
    }

    /// Install the desktop foreground helper on user request.
    fn install_helper(
        &self,
    ) -> Pin<Box<dyn Future<Output = std::result::Result<ForegroundHelper, String>> + Send + '_>>
    {
        Box::pin(async { Ok(ForegroundHelper::Unneeded) })
    }
}

/// No-op [`ForegroundWatcher`] for hosts without desktop auto-profile support (e.g. headless).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopForegroundWatcher;

impl ForegroundWatcher for NoopForegroundWatcher {
    fn start(&self, _tx: mpsc::UnboundedSender<Option<String>>) -> Option<Box<dyn ForegroundHook>> {
        None
    }

    fn list_processes(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Watches console/monitor power state for the "lights off on display sleep" feature.
pub trait DisplayPowerWatcher: Send + Sync {
    /// True if at least one display output or console display state source is available.
    /// Feeds `PlatformCapabilities::display_power_watch`; when false, UI hides the option.
    fn is_available(&self) -> bool;

    /// Enable or disable watching. `on_change(true)` = display off, `on_change(false)` = display on.
    /// Disabling must stop any background watcher and reset transient saved-lighting state.
    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>);
}

/// No-op [`DisplayPowerWatcher`] for environments without display power monitoring.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopDisplayPowerWatcher;

impl DisplayPowerWatcher for NoopDisplayPowerWatcher {
    fn is_available(&self) -> bool {
        false
    }

    fn set_enabled(&self, _enabled: bool, _on_change: Arc<dyn Fn(bool) + Send + Sync>) {}
}

/// Watches OS session lock/unlock state for the "lights off when locked" feature.
pub trait SessionLockWatcher: Send + Sync {
    /// True if session lock detection is supported in this environment.
    /// Feeds `PlatformCapabilities::session_lock_watch`; when false, UI hides the option.
    fn is_available(&self) -> bool;

    /// Enable or disable watching. `on_change(true)` = locked, `on_change(false)` = unlocked.
    /// Disabling must stop any background watcher.
    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>);
}

/// No-op [`SessionLockWatcher`] for environments without session lock monitoring.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopSessionLockWatcher;

impl SessionLockWatcher for NoopSessionLockWatcher {
    fn is_available(&self) -> bool {
        false
    }

    fn set_enabled(&self, _enabled: bool, _on_change: Arc<dyn Fn(bool) + Send + Sync>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noop_watchers_are_inert() {
        let fg = NoopForegroundWatcher;
        let (tx, _rx) = mpsc::unbounded_channel();
        assert!(fg.start(tx).is_none());
        assert_eq!(fg.list_processes(), Vec::<String>::new());

        let disp = NoopDisplayPowerWatcher;
        assert!(!disp.is_available());
        disp.set_enabled(true, Arc::new(|_| {}));

        let lock = NoopSessionLockWatcher;
        assert!(!lock.is_available());
        lock.set_enabled(true, Arc::new(|_| {}));
    }
}
