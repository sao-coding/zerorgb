//! Small differences between operating systems in the app. Both files export the same names, so
//! callers need no platform checks. Larger features (`system::power`, `system::auto_profile`,
//! `system::admin`) have their own platform files.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::*;
#[cfg(windows)]
pub use self::windows::*;

pub use zerorgb_service::PlatformCapabilities;
