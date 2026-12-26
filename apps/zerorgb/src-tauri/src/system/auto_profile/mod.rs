//! Desktop foreground-application detection for auto-profile switching.
//!
//! Implements [`zerorgb_service::ForegroundWatcher`] using the platform backends in
//! `windows.rs` and `linux.rs`, and exposes GNOME Wayland helper checks for the desktop UI.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

use tokio::sync::mpsc;
use zerorgb_service::{ForegroundHook, ForegroundWatcher};

/// The extension that lets us see the window in front where the desktop keeps it to itself (GNOME
/// on Wayland).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code, reason = "Windows never needs one")]
pub enum Helper {
    Unneeded,
    Missing,
    /// Installed; the desktop starts it at the next login.
    Relogin,
    Active,
}

pub async fn foreground_helper() -> Helper {
    platform::helper().await
}

/// Only on request of the user.
pub async fn install_foreground_helper() -> Result<Helper, String> {
    platform::install_helper().await
}

struct DesktopHook(platform::HookHandle);

impl ForegroundHook for DesktopHook {
    fn stop(self: Box<Self>) {
        self.0.stop();
    }
}

/// Desktop [`ForegroundWatcher`] backed by WinEvent hooks (Windows) or X11/Wayland (Linux).
#[derive(Debug, Default, Clone, Copy)]
pub struct DesktopForegroundWatcher;

impl ForegroundWatcher for DesktopForegroundWatcher {
    fn start(&self, tx: mpsc::UnboundedSender<Option<String>>) -> Option<Box<dyn ForegroundHook>> {
        platform::start_hook(tx).map(|h| Box::new(DesktopHook(h)) as Box<dyn ForegroundHook>)
    }

    fn list_processes(&self) -> Vec<String> {
        platform::list_processes()
    }
}
