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

/// What the operating system offers. The UI leaves out the settings of the rest.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Capabilities {
    /// The app can run as administrator, and start that way.
    pub elevation: bool,
    /// Some sensors and RAM lighting need the PawnIO driver, which the app installs.
    pub pawnio: bool,
    /// Auto-profile rules may need an extension of the desktop.
    pub foreground_helper: bool,
}
