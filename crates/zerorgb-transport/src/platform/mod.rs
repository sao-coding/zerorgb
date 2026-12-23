//! The operating system's side of the backends in this crate: which backend is the default, and what
//! its error codes mean. Both files export the same names, so the rest of the crate needs no
//! platform checks.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::*;
#[cfg(windows)]
pub use self::windows::*;
