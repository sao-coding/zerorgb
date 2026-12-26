//! Desktop display power watcher (X11 DPMS + kernel DRM on Linux; `GUID_CONSOLE_DISPLAY_STATE` on Windows).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::DesktopDisplayPowerWatcher;
#[cfg(windows)]
pub use self::windows::DesktopDisplayPowerWatcher;
