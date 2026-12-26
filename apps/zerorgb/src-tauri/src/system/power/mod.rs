//! Desktop display power and session lock watchers.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::{DesktopDisplayPowerWatcher, DesktopSessionLockWatcher};
#[cfg(windows)]
pub use self::windows::{DesktopDisplayPowerWatcher, DesktopSessionLockWatcher};
