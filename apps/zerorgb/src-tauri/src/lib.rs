mod commands;
mod daemon;
mod error;
mod platform;
mod state;
mod system;

use serde::Deserialize;
use std::sync::Arc;
use tauri::Manager;

use crate::daemon::{DaemonHost, DaemonManager};
use crate::state::AppState;

/// Delay of the startup app update check, so it never competes with startup.
const STARTUP_CHECK_DELAY: std::time::Duration = std::time::Duration::from_secs(8);

#[derive(Deserialize)]
struct StoreAutoCheckSettings {
    #[serde(default = "default_true")]
    auto_check_app_updates: bool,
}

fn default_true() -> bool {
    true
}

/// Background check after start: look for a new app version when enabled. Failures are logged,
/// never shown.
fn spawn_startup_checks(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_CHECK_DELAY).await;
        if !commands::app_update::is_configured(&app) {
            return;
        }
        let st = app.state::<AppState>();
        let auto_check = st
            .daemon
            .call("store_get_settings", serde_json::json!({}))
            .await
            .ok()
            .and_then(|v| serde_json::from_value::<StoreAutoCheckSettings>(v).ok())
            .is_some_and(|s| s.auto_check_app_updates);
        if !auto_check {
            return;
        }
        match commands::app_update::check(&app).await {
            Ok(Some(update)) => {
                let skipped = st
                    .daemon
                    .call("app_update_skipped_version", serde_json::json!({}))
                    .await
                    .ok()
                    .and_then(|v| serde_json::from_value::<Option<String>>(v).ok())
                    .flatten();
                if skipped.as_deref() != Some(update.version.as_str()) {
                    let _ = tauri::Emitter::emit(&app, "zerorgb://app-update-available", update);
                }
            }
            Ok(None) => {}
            Err(e) => tracing::info!("app update check: {}", e.message),
        }
    });
}

pub fn run() {
    // Fast path for logon/elevation launcher: spawn the daemon hidden without logging or Tauri.
    if daemon::should_start_daemon(std::env::args_os()) {
        std::process::exit(daemon::run_start_daemon());
    }

    let _log_guard = system::init_logging();
    tracing::info!(
        "zerorgb-app {} starting (pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    if system::admin::is_elevated() {
        tracing::warn!(
            "zerorgb-app is running elevated (Administrator); running unelevated is recommended"
        );
    }

    if std::env::args().any(|a| a == system::admin::INSTALL_PAWNIO_ARG) {
        tracing::info!("running headless PawnIO installation");
        std::process::exit(system::admin::install_pawnio_headless());
    }
    if let Some(code) = system::admin::run_admin_helper_if_requested() {
        std::process::exit(code);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            system::open_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![daemon::START_DAEMON_ARG]),
        ))
        .manage(commands::region::PickerState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_updater::Builder::new()
                .installer_args(platform::updater_installer_args())
                .build(),
        )
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(system::WINDOW_STATE_FLAGS)
                .with_filter(|label| label == system::MAIN_WINDOW)
                .skip_initial_state(system::MAIN_WINDOW)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::daemon::daemon_call,
            commands::daemon::quit_daemon,
            commands::runtime::read_media_preview,
            commands::app_settings::get_platform_capabilities,
            commands::app_settings::open_config_dir,
            commands::region::pick_region,
            commands::region::region_pick_monitor,
            commands::region::finish_region_pick,
            commands::logs::open_log_dir,
            commands::app_update::app_update_info,
            commands::app_update::app_update_check,
            commands::app_update::app_update_download,
            commands::app_update::app_update_install,
            commands::app_update::app_update_skip,
            commands::admin::get_admin_autostart_status,
            commands::admin::set_run_as_admin,
            commands::admin::set_autostart,
            commands::admin::relaunch_as_admin,
            commands::admin::install_pawnio,
        ])
        .setup(move |app| {
            let daemon = tauri::async_runtime::block_on(DaemonManager::connect_on_startup());
            let host: Arc<dyn DaemonHost> = Arc::new(app.handle().clone());
            tauri::async_runtime::block_on(daemon.spawn_event_bridge(host));

            app.manage(commands::app_update::AppUpdateState::default());
            app.manage(AppState { daemon });

            platform::quit_on_signals(app.handle());
            spawn_startup_checks(app.handle().clone());
            system::open_window(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build tauri app")
        .run(|_app, _ev| {});
}
