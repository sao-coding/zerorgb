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

pub use zerorgb_service::ForegroundHelper as Helper;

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

    fn helper_status(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Helper> + Send + '_>> {
        Box::pin(platform::helper())
    }

    fn install_helper(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Helper, String>> + Send + '_>>
    {
        Box::pin(platform::install_helper())
    }
}
