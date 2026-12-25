//! Screen capture for the `ScreenGrid` signal.
//!
//! The capture thread exists only while the signal has subscribers (see
//! `zerorgb_engine::signals`); dropping the last subscription joins it and releases the capture.

use zerorgb_engine::signals::{SignalKind, SignalSource};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

/// Monitors attached to the desktop, for the monitor choice of screen effects.
pub fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
    platform::list_displays()
}

/// Registers the source for `SignalKind::ScreenGrid`.
pub fn register(sources: &mut Vec<(SignalKind, Box<dyn SignalSource>)>) {
    sources.push((SignalKind::ScreenGrid, Box::new(platform::Capture)));
}
