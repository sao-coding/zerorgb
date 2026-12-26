//! Linux autostart (systemd user unit when installed, otherwise `~/.config/autostart` via
//! `tauri-plugin-autostart`).

use std::process::Stdio;
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

use crate::daemon::systemd_user_unit_exists;
use crate::error::{internal_key, Result};

const USER_UNIT_NAME: &str = "zerorgb.service";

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

#[allow(clippy::unnecessary_wraps)]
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
    if systemd_user_unit_exists() {
        return crate::platform::system_command("systemctl")
            .args(["--user", "is-enabled", "--quiet", USER_UNIT_NAME])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    }
    app.autolaunch().is_enabled().unwrap_or(false)
}

pub fn standard_autostart_set(app: &AppHandle, enabled: bool) -> Result<()> {
    if systemd_user_unit_exists() {
        let action = if enabled { "enable" } else { "disable" };
        let output = crate::platform::system_command("systemctl")
            .args(["--user", action, USER_UNIT_NAME])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| {
                internal_key(
                    "errors.autostart.registryFailed",
                    format!("failed to run systemctl --user {action}: {e}"),
                )
                .with_param("detail", e.to_string())
            })?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(internal_key(
                "errors.autostart.registryFailed",
                format!("systemctl --user {action} failed: {detail}"),
            )
            .with_param("detail", detail));
        }
        return Ok(());
    }

    let mgr = app.autolaunch();
    let is_on = mgr.is_enabled().unwrap_or(false);
    if enabled && !is_on {
        mgr.enable().map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to enable desktop autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    } else if !enabled && is_on {
        mgr.disable().map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to disable desktop autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    }
    Ok(())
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
