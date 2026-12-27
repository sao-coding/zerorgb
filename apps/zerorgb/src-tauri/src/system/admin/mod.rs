//! Administrator elevation, daemon autostart, and the PawnIO driver.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(not(any(windows, target_os = "linux")))]
use self::unsupported as platform;
#[cfg(windows)]
use self::windows as platform;

#[cfg(windows)]
pub use platform::replace_legacy_task;
pub use platform::{
    delete_admin_task_via_uac, install_pawnio, install_pawnio_headless, is_elevated,
    register_admin_task_via_uac, run_admin_helper_if_requested, schtasks_autostart_enabled,
    schtasks_exists, schtasks_run, standard_autostart_is_enabled, standard_autostart_set,
    start_daemon_elevated_uac,
};

pub const INSTALL_PAWNIO_ARG: &str = "--install-pawnio";

#[cfg(not(any(windows, target_os = "linux")))]
#[allow(clippy::unnecessary_wraps)]
mod unsupported {
    use tauri::AppHandle;
    use tauri_plugin_autostart::ManagerExt;

    use crate::error::{internal_key, Result};

    pub fn is_elevated() -> bool {
        false
    }

    pub fn run_admin_helper_if_requested() -> Option<i32> {
        None
    }

    pub fn schtasks_exists() -> bool {
        false
    }

    pub fn schtasks_autostart_enabled() -> bool {
        false
    }

    pub fn schtasks_run() -> Result<()> {
        Err(internal_key(
            "errors.admin.unsupported",
            "administrator elevation is only supported on Windows",
        ))
    }

    pub fn register_admin_task_via_uac(_autostart: bool) -> Result<()> {
        Err(internal_key(
            "errors.admin.unsupported",
            "administrator elevation is only supported on Windows",
        ))
    }

    pub fn delete_admin_task_via_uac() -> Result<()> {
        Ok(())
    }

    pub fn start_daemon_elevated_uac() -> Result<()> {
        Err(internal_key(
            "errors.admin.unsupported",
            "administrator elevation is only supported on Windows",
        ))
    }

    pub fn standard_autostart_is_enabled(app: &AppHandle) -> bool {
        app.autolaunch().is_enabled().unwrap_or(false)
    }

    pub fn standard_autostart_set(app: &AppHandle, enabled: bool) -> Result<()> {
        let mgr = app.autolaunch();
        let res = if enabled { mgr.enable() } else { mgr.disable() };
        res.map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to update autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })
    }

    pub fn install_pawnio() -> Result<u32> {
        Err(internal_key(
            "errors.pawnio.installFailed",
            "PawnIO is only supported on Windows",
        ))
    }

    pub fn install_pawnio_headless() -> i32 {
        1
    }
}
