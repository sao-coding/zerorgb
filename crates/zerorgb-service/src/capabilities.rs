//! Platform capability flags exposed to front-ends.

use serde::{Deserialize, Serialize};

/// Capabilities reported by the host platform (desktop Tauri or headless daemon).
///
/// The front-end hides or disables controls whose capability is `false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    /// App can elevate / run as administrator (Windows desktop only).
    pub elevation: bool,
    /// Sensors/RAM lighting may require PawnIO driver installation (Windows desktop only).
    pub pawnio: bool,
    /// Auto-profile rules may need a desktop foreground helper (Linux Wayland desktop only).
    pub foreground_helper: bool,
    /// OS login autostart can be toggled from UI (desktop only).
    pub autostart: bool,
    /// Foreground-app auto-profile switching is available (desktop only).
    pub auto_profile: bool,
    /// In-app self-updater (`tauri-plugin-updater`) is available (desktop only).
    pub app_update: bool,
    /// Transparent monitor region-picker overlay is available (desktop Tauri only).
    pub region_picker: bool,
    /// Native OS file picker dialogs (`tauri-plugin-dialog`) are available (desktop Tauri only).
    pub local_file_dialogs: bool,
    /// Opening local folders in OS file manager is available (desktop Tauri only).
    pub open_local_folders: bool,
    /// System tray icon/menu exists (desktop Tauri only).
    pub tray: bool,
    /// Screen capture source (`DisplayOption` / `screen` effect param) is available.
    pub screen_capture: bool,
    /// Audio loopback capture source (`AudioDeviceOption`) is available.
    pub audio_capture: bool,
    /// Video / animated GIF H.264 transcoding is available.
    #[serde(default)]
    pub video_transcode: bool,
    /// "Lights off when display turns off" watcher is supported (at least one display connected).
    pub display_power_watch: bool,
    /// "Lights off when session is locked" watcher is supported.
    pub session_lock_watch: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_capabilities_are_all_false() {
        let caps = PlatformCapabilities::default();
        assert!(!caps.elevation);
        assert!(!caps.pawnio);
        assert!(!caps.foreground_helper);
        assert!(!caps.autostart);
        assert!(!caps.auto_profile);
        assert!(!caps.app_update);
        assert!(!caps.region_picker);
        assert!(!caps.local_file_dialogs);
        assert!(!caps.open_local_folders);
        assert!(!caps.tray);
        assert!(!caps.screen_capture);
        assert!(!caps.audio_capture);
        assert!(!caps.video_transcode);
        assert!(!caps.display_power_watch);
        assert!(!caps.session_lock_watch);
    }
}
