//! Shared host message-window abstraction (hidden top-level `WS_POPUP` window on Windows).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use self::windows::*;
