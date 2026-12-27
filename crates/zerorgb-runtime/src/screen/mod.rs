//! Screen capture for the `ScreenGrid` signal.
//!
//! The capture thread exists only while the signal has subscribers (see
//! `zerorgb_engine::signals`); dropping the last subscription joins it and releases the capture.

use zerorgb_engine::signals::{SignalKind, SignalSource};

#[cfg(feature = "screen-capture")]
#[cfg(target_os = "linux")]
mod linux;
#[cfg(feature = "screen-capture")]
#[cfg(windows)]
mod windows;

#[cfg(feature = "screen-capture")]
#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(feature = "screen-capture")]
#[cfg(windows)]
use self::windows as platform;

#[cfg(feature = "screen-capture")]
mod enabled {
    use super::platform;
    use zerorgb_engine::signals::{SignalKind, SignalSource};

    pub(super) fn is_supported() -> bool {
        platform::is_available()
    }

    pub(super) fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
        platform::list_displays()
    }

    pub(super) fn register(
        sources: &mut Vec<(SignalKind, Box<dyn SignalSource>)>,
        screencast_tokens_path: Option<std::path::PathBuf>,
    ) {
        sources.push((
            SignalKind::ScreenGrid,
            Box::new(platform::capture(screencast_tokens_path)),
        ));
    }
}

#[cfg(not(feature = "screen-capture"))]
mod disabled {
    use zerorgb_engine::signals::{SignalKind, SignalSource};

    pub(super) fn is_supported() -> bool {
        false
    }

    pub(super) fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
        Vec::new()
    }

    pub(super) fn register(
        _sources: &mut Vec<(SignalKind, Box<dyn SignalSource>)>,
        _screencast_tokens_path: Option<std::path::PathBuf>,
    ) {
    }
}

#[cfg(not(feature = "screen-capture"))]
use self::disabled as backend;
#[cfg(feature = "screen-capture")]
use self::enabled as backend;

/// Returns `true` when screen capture is compiled in and available on this host.
pub fn is_supported() -> bool {
    backend::is_supported()
}

/// Monitors attached to the desktop, for the monitor choice of screen effects.
pub fn list_displays() -> Vec<zerorgb_api::DisplayOption> {
    backend::list_displays()
}

/// Registers the source for `SignalKind::ScreenGrid` with an optional screencast token path.
pub fn register(
    sources: &mut Vec<(SignalKind, Box<dyn SignalSource>)>,
    screencast_tokens_path: Option<std::path::PathBuf>,
) {
    backend::register(sources, screencast_tokens_path);
}
