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

/// Registers the source for `SignalKind::ScreenGrid` with an optional screencast token path.
pub fn register(
    sources: &mut Vec<(SignalKind, Box<dyn SignalSource>)>,
    screencast_tokens_path: Option<std::path::PathBuf>,
) {
    sources.push((
        SignalKind::ScreenGrid,
        Box::new(platform::capture(screencast_tokens_path)),
    ));
}
