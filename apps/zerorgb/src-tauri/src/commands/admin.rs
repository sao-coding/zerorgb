//! Administrator elevation, autostart (Registry / Task Scheduler), and PawnIO installation.

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;

use crate::error::{internal_key, Result};
use crate::platform;
use crate::state::AppState;
use crate::system::admin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code, reason = "each platform has its own")]
pub enum AutostartMethod {
    None,
    Registry,
    ScheduledTask,
    /// `~/.config/autostart` on Linux.
    DesktopEntry,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdminAutostartStatus {
    pub is_elevated: bool,
    pub run_as_admin: bool,
    pub autostart_enabled: bool,
    pub autostart_method: AutostartMethod,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallPawnioResult {
    pub reboot_required: bool,
}

fn current_status(app: &AppHandle, state: &AppState) -> AdminAutostartStatus {
    let is_elevated = admin::is_elevated();
    let run_as_admin = platform::CAPABILITIES.elevation && state.service.profiles().run_as_admin();
    let has_task = admin::schtasks_exists();
    let has_registry = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart_method = if has_task {
        AutostartMethod::ScheduledTask
    } else if has_registry {
        platform::AUTOSTART_METHOD
    } else {
        AutostartMethod::None
    };
    AdminAutostartStatus {
        is_elevated,
        run_as_admin,
        autostart_enabled: has_task || has_registry,
        autostart_method,
    }
}

fn disable_registry_autostart(app: &AppHandle) -> Result<()> {
    let mgr = app.autolaunch();
    if mgr.is_enabled().unwrap_or(false) {
        mgr.disable().map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to disable registry autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    }
    Ok(())
}

fn enable_registry_autostart(app: &AppHandle) -> Result<()> {
    let mgr = app.autolaunch();
    if !mgr.is_enabled().unwrap_or(false) {
        mgr.enable().map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to enable registry autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_admin_autostart_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AdminAutostartStatus {
    current_status(&app, &state)
}

#[tauri::command]
pub fn set_run_as_admin(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AdminAutostartStatus> {
    let was_autostart = admin::schtasks_exists() || app.autolaunch().is_enabled().unwrap_or(false);
    state.service.profiles().set_run_as_admin(enabled)?;

    if was_autostart {
        if enabled {
            if admin::is_elevated() {
                let exe = std::env::current_exe().map_err(|e| {
                    internal_key(
                        "errors.autostart.taskCreateFailed",
                        format!("cannot resolve current executable: {e}"),
                    )
                    .with_param("detail", e.to_string())
                })?;
                admin::schtasks_create(&exe)?;
                disable_registry_autostart(&app)?;
            }
            // If not elevated yet, keep the registry entry until the user relaunches as admin
            // (startup automatically migrates it to Task Scheduler once elevated).
        } else {
            enable_registry_autostart(&app)?;
            admin::schtasks_delete()?;
        }
    }

    Ok(current_status(&app, &state))
}

#[tauri::command]
pub fn set_autostart(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AdminAutostartStatus> {
    if enabled {
        if platform::CAPABILITIES.elevation && state.service.profiles().run_as_admin() {
            let exe = std::env::current_exe().map_err(|e| {
                internal_key(
                    "errors.autostart.taskCreateFailed",
                    format!("cannot resolve current executable: {e}"),
                )
                .with_param("detail", e.to_string())
            })?;
            admin::schtasks_create(&exe)?;
            disable_registry_autostart(&app)?;
        } else {
            enable_registry_autostart(&app)?;
            admin::schtasks_delete()?;
        }
    } else {
        disable_registry_autostart(&app)?;
        admin::schtasks_delete()?;
    }

    Ok(current_status(&app, &state))
}

#[tauri::command]
pub fn relaunch_as_admin(app: AppHandle) -> Result<()> {
    admin::relaunch_as_admin()?;
    // Give the IPC response a brief moment to flush before shutting down and exiting.
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        crate::system::quit(&app);
    });
    Ok(())
}

#[tauri::command]
pub async fn install_pawnio() -> Result<InstallPawnioResult> {
    let code = tauri::async_runtime::spawn_blocking(admin::install_pawnio)
        .await
        .map_err(|e| {
            internal_key(
                "errors.pawnio.installFailed",
                format!("PawnIO install task failed: {e}"),
            )
            .with_param("detail", e.to_string())
        })??;
    Ok(InstallPawnioResult {
        reboot_required: code == 3010,
    })
}
