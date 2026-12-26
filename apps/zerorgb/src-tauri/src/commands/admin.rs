//! Daemon administrator elevation, autostart (Registry / Task Scheduler / DesktopEntry),
//! and PawnIO installation.

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, State};

use crate::daemon::DaemonHost;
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

#[derive(Debug, Clone, Copy, Default, Deserialize)]
struct DaemonElevation {
    is_elevated: bool,
    run_as_admin: bool,
}

async fn fetch_daemon_elevation(state: &AppState) -> DaemonElevation {
    state
        .daemon
        .call("get_daemon_elevation", serde_json::json!({}))
        .await
        .ok()
        .and_then(|v| serde_json::from_value::<DaemonElevation>(v).ok())
        .unwrap_or_default()
}

fn current_status_from_daemon(app: &AppHandle, daemon: DaemonElevation) -> AdminAutostartStatus {
    let has_task_autostart = admin::schtasks_autostart_enabled();
    let has_standard_autostart = admin::standard_autostart_is_enabled(app);
    let autostart_method = if has_task_autostart {
        AutostartMethod::ScheduledTask
    } else if has_standard_autostart {
        platform::AUTOSTART_METHOD
    } else {
        AutostartMethod::None
    };
    AdminAutostartStatus {
        is_elevated: daemon.is_elevated,
        run_as_admin: platform::CAPABILITIES.elevation && daemon.run_as_admin,
        autostart_enabled: has_task_autostart || has_standard_autostart,
        autostart_method,
    }
}

#[tauri::command]
pub async fn get_admin_autostart_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AdminAutostartStatus> {
    let daemon = fetch_daemon_elevation(&state).await;
    Ok(current_status_from_daemon(&app, daemon))
}

#[tauri::command]
pub async fn set_run_as_admin(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AdminAutostartStatus> {
    let was_autostart =
        admin::schtasks_autostart_enabled() || admin::standard_autostart_is_enabled(&app);

    if enabled {
        admin::register_admin_task_via_uac(was_autostart)?;
        let val = state
            .daemon
            .call(
                "set_daemon_run_as_admin",
                serde_json::json!({ "enabled": true }),
            )
            .await?;
        let daemon: DaemonElevation = serde_json::from_value(val).unwrap_or_default();
        if admin::standard_autostart_is_enabled(&app) {
            admin::standard_autostart_set(&app, false)?;
        }
        Ok(current_status_from_daemon(&app, daemon))
    } else {
        admin::delete_admin_task_via_uac()?;
        let val = state
            .daemon
            .call(
                "set_daemon_run_as_admin",
                serde_json::json!({ "enabled": false }),
            )
            .await?;
        let daemon: DaemonElevation = serde_json::from_value(val).unwrap_or_default();
        if was_autostart {
            admin::standard_autostart_set(&app, true)?;
        }
        Ok(current_status_from_daemon(&app, daemon))
    }
}

#[tauri::command]
pub async fn set_autostart(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AdminAutostartStatus> {
    let daemon = fetch_daemon_elevation(&state).await;
    if platform::CAPABILITIES.elevation && daemon.run_as_admin {
        admin::register_admin_task_via_uac(enabled)?;
        if admin::standard_autostart_is_enabled(&app) {
            admin::standard_autostart_set(&app, false)?;
        }
    } else {
        admin::standard_autostart_set(&app, enabled)?;
        if !enabled && admin::schtasks_exists() {
            admin::delete_admin_task_via_uac()?;
        }
    }
    Ok(current_status_from_daemon(&app, daemon))
}

/// Restart the **daemon** with administrator privileges (via the registered logon task or a UAC
/// `runas` prompt on `--start-daemon`) and reconnect the unelevated UI window.
#[tauri::command]
pub async fn relaunch_as_admin(app: AppHandle, state: State<'_, AppState>) -> Result<()> {
    if !platform::CAPABILITIES.elevation {
        return Err(internal_key(
            "errors.admin.unsupported",
            "administrator elevation is only supported on Windows",
        ));
    }
    state.daemon.shutdown_and_wait().await?;
    if admin::schtasks_exists() {
        admin::schtasks_run()?;
    } else {
        admin::start_daemon_elevated_uac()?;
    }
    let host: Arc<dyn DaemonHost> = Arc::new(app);
    state.daemon.wait_and_reconnect(host).await?;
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
