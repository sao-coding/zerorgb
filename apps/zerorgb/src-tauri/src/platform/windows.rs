use std::path::Path;

use tauri::{AppHandle, Url, WebviewWindow};

use super::PlatformCapabilities;
use crate::commands::admin::AutostartMethod;

pub const CAPABILITIES: PlatformCapabilities = PlatformCapabilities {
    elevation: true,
    pawnio: true,
    foreground_helper: false,
    autostart: true,
    auto_profile: true,
    app_update: true,
    region_picker: true,
    local_file_dialogs: true,
    open_local_folders: true,
    tray: true,
    screen_capture: true,
    audio_capture: true,
    video_transcode: true,
    // Set dynamically by ProfileService from DisplayPowerWatcher::is_available().
    display_power_watch: false,
    // Set dynamically by ProfileService from SessionLockWatcher::is_available().
    session_lock_watch: false,
};

/// How autostart works without administrator rights.
pub const AUTOSTART_METHOD: AutostartMethod = AutostartMethod::Registry;

/// Open `dir` in the file manager without waiting for it.
pub fn open_folder(dir: &Path) -> std::io::Result<()> {
    // explorer.exe returns exit code 1 even on success, so only spawn failures are errors.
    std::process::Command::new("explorer")
        .arg(dir)
        .spawn()
        .map(drop)
}

/// Open `url` in the default browser.
pub fn open_website(url: &Url) -> std::io::Result<()> {
    open::that_detached(url.as_str())
}

/// Start the app again.
pub fn restart(app: &AppHandle) -> ! {
    app.restart()
}

/// Not installed with the NSIS installer? That installer puts `uninstall.exe` into the install
/// folder next to the executable; a portable zip never has it. Documented in
/// docs/plugin-store.md.
pub fn is_portable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| !d.join("uninstall.exe").is_file()))
        .unwrap_or(true)
}

/// Windows ends programs through their windows, which Tauri handles.
pub fn quit_on_signals(_app: &AppHandle) {}

/// Gets `window` out of the way of the region picker.
pub fn put_away(window: &WebviewWindow) {
    let _ = window.minimize();
}

/// The reverse of [`put_away`].
pub fn bring_back(window: &WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// Makes the region picker fill its monitor; its position and size already do.
pub fn cover_monitor(_picker: &WebviewWindow, _position: (i32, i32), _size: (u32, u32)) {}

/// Closes the region picker.
pub fn close_picker(picker: &WebviewWindow) {
    let _ = picker.close();
}
