//! Small differences between operating systems in this crate. Both files export the same names, so
//! callers need no platform checks. The media sources (`audio`, `screen`, `h264`) have their own
//! platform files.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::*;
#[cfg(windows)]
pub use self::windows::*;
