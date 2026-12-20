mod commands;
mod error;
mod http_api;
mod i18n;
mod mqtt;
mod openrgb;
mod profiles;
mod state;
mod system;

use std::sync::Arc;
use tauri::{Emitter, Manager, RunEvent};
use zerorgb_api::ControlPlane;
use zerorgb_runtime::{Runtime, RuntimeConfig};

use crate::state::AppState;

/// Name of the Tauri event the frontend listens to.
pub const EVENT_NAME: &str = "zerorgb://event";
/// Emitted once after the startup check when the plugin store has updates or recommendations:
/// `{updates, recommendations}`.
pub const STORE_EVENT: &str = "zerorgb://store";
/// Emitted when the startup check finds a newer app version (payload: `AvailableUpdate`).
pub const APP_UPDATE_AVAILABLE_EVENT: &str = "zerorgb://app-update-available";

/// Delay of the startup update checks, so they never compete with device start-up.
const STARTUP_CHECK_DELAY: std::time::Duration = std::time::Duration::from_secs(8);

/// Background checks after start: refresh the plugin index (cached for offline use) and look for
/// a new app version, each only when its setting is on. Failures are logged, never shown.
fn spawn_startup_checks(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_CHECK_DELAY).await;
        let store = app.state::<commands::store::StoreState>().0.clone();
        let settings = store.settings();
        if settings.check_updates_on_startup && store.is_configured() {
            let s = store.clone();
            match tauri::async_runtime::spawn_blocking(move || s.refresh()).await {
                Ok(Ok(loaded)) => {
                    if let Some(rt) = app.state::<AppState>().runtime.clone() {
                        if let Ok(plugins) = commands::store::loaded_plugins(&rt) {
                            let view = store.view(&loaded, &plugins, &rt.present_endpoints());
                            if !view.updates.is_empty() || !view.recommendations.is_empty() {
                                let _ = app.emit(
                                    STORE_EVENT,
                                    serde_json::json!({
                                        "updates": view.updates.len(),
                                        "recommendations": view.recommendations.len(),
                                    }),
                                );
                            }
                        }
                    }
                }
                Ok(Err(e)) => tracing::info!("plugin index check: {e}"),
                Err(e) => tracing::warn!("plugin index check failed: {e}"),
            }
        }
        if settings.auto_check_app_updates && commands::app_update::is_configured(&app) {
            match commands::app_update::check(&app).await {
                Ok(Some(update)) => {
                    let skipped = app.state::<AppState>().profiles.skipped_update_version();
                    if skipped.as_deref() != Some(update.version.as_str()) {
                        let _ = app.emit(APP_UPDATE_AVAILABLE_EVENT, update);
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::info!("app update check: {}", e.message),
            }
        }
    });
}

pub fn run() {
    // The built-in MQTT broker runs as a hidden child process of this same executable. Handle it
    // before anything else (no window, no logging, no single-instance handshake).
    if std::env::args().any(|a| a == zerorgb_mqtt::broker::CHILD_ARG) {
        std::process::exit(zerorgb_mqtt::broker::run_child());
    }
    let _log_guard = system::init_logging();
    tracing::info!(
        "zerorgb {} starting (pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    if std::env::args().any(|a| a == system::admin::INSTALL_PAWNIO_ARG) {
        tracing::info!("running headless PawnIO installation");
        std::process::exit(system::admin::install_pawnio_headless());
    }
    if let Some(parent_pid) = system::admin::parse_relaunch_from_arg() {
        system::admin::wait_for_parent_exit(parent_pid, std::time::Duration::from_secs(10));
    }
    let minimized = std::env::args().any(|a| a == "--minimized");

    let initial_profiles =
        profiles::store::ProfileStore::load(system::config_dir().map(|d| d.join("config.json")));
    let elevated = system::admin::is_elevated();
    tracing::info!(
        elevated,
        run_as_admin = initial_profiles.run_as_admin(),
        minimized,
        "startup privilege check"
    );
    if initial_profiles.run_as_admin() && !elevated {
        tracing::info!("run_as_admin is enabled and process is not elevated; relaunching as admin");
        match system::admin::relaunch_as_admin() {
            Ok(()) => {
                tracing::info!("relaunched as administrator, exiting unelevated process");
                std::process::exit(0);
            }
            Err(e) => {
                tracing::warn!("auto-elevation skipped: {}", e.message);
            }
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            system::open_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![system::admin::AUTOSTART_ARG]),
        ))
        .manage(commands::region::PickerState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(system::WINDOW_STATE_FLAGS)
                .with_filter(|label| label == system::MAIN_WINDOW)
                .skip_initial_state(system::MAIN_WINDOW)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::runtime::query,
            commands::runtime::execute,
            commands::runtime::startup_error,
            commands::runtime::display_preview,
            commands::runtime::read_zone_colors,
            commands::runtime::read_media_preview,
            commands::canvases::list_canvases,
            commands::canvases::import_canvas_asset,
            commands::canvases::save_canvas,
            commands::canvases::rename_canvas,
            commands::canvases::duplicate_canvas,
            commands::canvases::delete_canvas,
            commands::canvases::export_canvas_zip,
            commands::canvases::export_canvas_data_zip,
            commands::canvases::export_design_template_zip,
            commands::canvases::import_design_zip,
            commands::canvases::import_package_zip,
            commands::canvases::list_design_templates,
            commands::canvases::list_local_designs,
            commands::canvases::apply_canvas_to_screen,
            commands::canvases::preview_widget_sample,
            commands::canvases::preview_design_thumbnail,
            commands::profiles::profile_list,
            commands::profiles::profile_active,
            commands::profiles::profile_save,
            commands::profiles::profile_apply,
            commands::profiles::profile_rename,
            commands::profiles::profile_delete,
            commands::profiles::profile_import,
            commands::profiles::profile_export,
            commands::profiles::config_import,
            commands::profiles::config_export,
            commands::i18n::i18n_catalog,
            commands::i18n::i18n_get_locale,
            commands::i18n::i18n_set_locale,
            commands::i18n::i18n_apply_tray,
            commands::mqtt::get_mqtt_config,
            commands::mqtt::set_mqtt_config,
            commands::mqtt::get_mqtt_status,
            commands::mqtt::get_mqtt_broker_status,
            commands::mqtt::test_mqtt_connection,
            commands::mqtt::get_discovered_mqtt_lights,
            commands::mqtt::scan_mqtt_mdns,
            commands::mqtt::scan_mqtt,
            commands::mqtt::get_mqtt_subscriptions,
            commands::http_api::get_http_api,
            commands::http_api::set_http_api_config,
            commands::http_api::regenerate_http_token,
            commands::http_api::get_http_api_status,
            commands::openrgb::get_openrgb_server,
            commands::openrgb::set_openrgb_server_config,
            commands::store::store_index,
            commands::store::store_updates,
            commands::store::store_recommendations,
            commands::store::store_install,
            commands::store::store_uninstall,
            commands::store::store_installed,
            commands::store::store_install_widget,
            commands::store::store_uninstall_widget,
            commands::store::store_install_design,
            commands::store::store_uninstall_design,
            commands::store::store_get_settings,
            commands::store::store_set_settings,
            commands::app_settings::get_app_settings,
            commands::app_settings::update_app_settings,
            commands::app_settings::get_auto_profile_config,
            commands::app_settings::set_auto_profile_config,
            commands::app_settings::list_running_processes,
            commands::app_settings::config_dir_path,
            commands::app_settings::open_config_dir,
            commands::region::pick_region,
            commands::region::region_pick_monitor,
            commands::region::finish_region_pick,
            commands::logs::log_dir,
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
            commands::html_widgets::list_html_widgets,
            commands::html_widgets::get_html_widget,
            commands::html_widgets::save_html_widget,
            commands::html_widgets::create_html_widget,
            commands::html_widgets::import_html_widget,
            commands::html_widgets::export_html_widget,
            commands::html_widgets::delete_html_widget,
            commands::html_widgets::preview_html,
            commands::html_widgets::html_context_sample,
            commands::html_widgets::html_engine_status,
            commands::html_widgets::html_engine_download,
        ])
        .setup(move |app| {
            let (runtime, startup_error) = match Runtime::start(RuntimeConfig::from_env()) {
                Ok(rt) => (Some(rt), None),
                Err(e) => {
                    tracing::error!("runtime failed to start: {e:#}");
                    (None, Some(format!("{e:#}")))
                }
            };

            let profiles = profiles::store::ProfileStore::load(
                system::config_dir().map(|d| d.join("config.json")),
            );
            let (auto_rules, off_on_display_sleep) = profiles.auto_profile_config();
            let auto_profile = system::auto_profile::AutoProfileManager::new();

            if let Some(rt) = &runtime {
                system::power::spawn_power_listener(rt.clone(), off_on_display_sleep);

                let cp: Arc<dyn ControlPlane> = rt.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = zerorgb_pipe::serve(cp, zerorgb_api::wire::PIPE_NAME).await {
                        tracing::error!("pipe server stopped: {e}");
                    }
                });

                // Debounced (500 ms trailing) auto-save writer for config.json.
                let autosave_notify = Arc::new(tokio::sync::Notify::new());
                {
                    let handle = app.handle().clone();
                    let notify = Arc::clone(&autosave_notify);
                    tauri::async_runtime::spawn(async move {
                        loop {
                            notify.notified().await;
                            loop {
                                tokio::select! {
                                    () = tokio::time::sleep(std::time::Duration::from_millis(500)) => break,
                                    () = notify.notified() => {}
                                }
                            }
                            if let Some(st) = handle.try_state::<AppState>() {
                                if let Err(e) = st.profiles.flush() {
                                    tracing::warn!("profile auto-save failed: {}", e.message);
                                }
                            }
                        }
                    });
                }

                // Forward runtime events to the frontend (emit is a no-op without listeners).
                let mut rx = rt.subscribe();
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    use tokio::sync::broadcast::error::RecvError;
                    loop {
                        match rx.recv().await {
                            Ok(ev) => {
                                match ev {
                                    zerorgb_api::Event::DeviceAdded(ref snap) => {
                                        if let Some(st) = handle.try_state::<AppState>() {
                                            if let Some(rt) = &st.runtime {
                                                let target_id = st
                                                    .auto_profile
                                                    .current_applied_id()
                                                    .or_else(|| st.profiles.active());
                                                if let Some(active_id) = target_id {
                                                    if st.profiles.needs_seed_from_live() {
                                                        if st
                                                            .profiles
                                                            .seed_active_from_live(vec![
                                                                profiles::types::DeviceProfile::from_snapshot(snap),
                                                            ])
                                                            .is_ok()
                                                        {
                                                            let _ = handle.emit(
                                                                commands::profiles::PROFILES_EVENT,
                                                                st.profiles.changed_payload(),
                                                            );
                                                        }
                                                    } else if !st
                                                        .profiles
                                                        .has_device(&active_id, &snap.info.id)
                                                    {
                                                        if let Ok(true) = st.profiles.upsert_device(
                                                            &active_id,
                                                            profiles::types::DeviceProfile::from_snapshot(snap),
                                                        ) {
                                                            let _ = handle.emit(
                                                                commands::profiles::PROFILES_EVENT,
                                                                st.profiles.changed_payload(),
                                                            );
                                                        }
                                                    } else if let Ok(profile) =
                                                        st.profiles.get(&active_id)
                                                    {
                                                        let _apply = st.begin_apply();
                                                        if profiles::apply::apply_device(
                                                            rt,
                                                            &profile,
                                                            &snap.info.id,
                                                        ) {
                                                            profiles::emit_device_states(
                                                                &handle,
                                                                rt,
                                                                std::slice::from_ref(&snap.info.id),
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    zerorgb_api::Event::StateChanged(ref snap) => {
                                        if let Some(st) = handle.try_state::<AppState>() {
                                            if st.apply_depth.load(std::sync::atomic::Ordering::Acquire)
                                                == 0
                                            {
                                                let target_id = st
                                                    .auto_profile
                                                    .current_applied_id()
                                                    .or_else(|| st.profiles.active());
                                                if let Some(active_id) = target_id {
                                                    if st.profiles.upsert_device_deferred(
                                                        &active_id,
                                                        profiles::types::DeviceProfile::from_snapshot(snap),
                                                    ) {
                                                        autosave_notify.notify_one();
                                                        let _ = handle.emit(
                                                            commands::profiles::PROFILES_EVENT,
                                                            st.profiles.changed_payload(),
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                                let _ = handle.emit(EVENT_NAME, ev);
                            }
                            Err(RecvError::Lagged(_)) => {}
                            Err(RecvError::Closed) => break,
                        }
                    }
                });
            }
            let profiles = initial_profiles;
            if system::admin::is_elevated() && profiles.run_as_admin() {
                use tauri_plugin_autostart::ManagerExt;
                let mgr = app.autolaunch();
                if mgr.is_enabled().unwrap_or(false) && !system::admin::schtasks_exists() {
                    if let Ok(exe) = std::env::current_exe() {
                        if let Err(e) = system::admin::schtasks_create(&exe) {
                            tracing::warn!(
                                "autostart migration to Task Scheduler failed: {}",
                                e.message
                            );
                        } else {
                            let _ = mgr.disable();
                        }
                    }
                }
            }
            if let Some(rt) = &runtime {
                if profiles.needs_seed_from_live() {
                    if let Ok(devices) = profiles::capture::capture(rt) {
                        let _ = profiles.seed_active_from_live(devices);
                    }
                } else if let Some(active_id) = profiles.active() {
                    if let Ok(profile) = profiles.get(&active_id) {
                        let touched = profiles::apply::apply(rt, &profile);
                        tracing::info!(
                            "applied active profile {:?} to {} device(s) on startup",
                            profile.name,
                            touched.len()
                        );
                    }
                }
            }
            let locale = profiles.locale();
            let mqtt_cfg = profiles.mqtt_config();
            let mqtt = runtime.as_ref().map(|rt| {
                let handle = app.handle().clone();
                let handle_disc = app.handle().clone();
                let on_status: zerorgb_mqtt::StatusCallback = Arc::new(move |st| {
                    let _ = handle.emit(mqtt::MQTT_STATUS_EVENT, st);
                });
                let on_disc: zerorgb_mqtt::DiscoveredCallback = Arc::new(move |list| {
                    let _ = handle_disc.emit(mqtt::MQTT_DISCOVERED_EVENT, list);
                });
                let cp: Arc<dyn ControlPlane> = rt.clone();
                let host: Arc<dyn zerorgb_mqtt::DriverHost> =
                    Arc::new(mqtt::RuntimeDriverHost(rt.clone()));
                let mgr = tauri::async_runtime::block_on(async move {
                    zerorgb_mqtt::MqttManagerHandle::start(
                        mqtt_cfg,
                        cp,
                        host,
                        Some(on_status),
                        Some(on_disc),
                    )
                });
                let handle_broker = app.handle().clone();
                mgr.on_broker_change(Arc::new(move |st| {
                    let _ = handle_broker.emit(mqtt::MQTT_BROKER_EVENT, st);
                }));
                mgr
            });
            let http_cfg = profiles.http_config();
            let http = runtime.as_ref().map(|rt| {
                let token = if http_cfg.enabled {
                    profiles.ensure_http_token().unwrap_or_else(|e| {
                        tracing::warn!("cannot persist API token: {e:?}");
                        zerorgb_http::generate_token()
                    })
                } else {
                    profiles.http_token().unwrap_or_default()
                };
                let handle = app.handle().clone();
                let on_status: zerorgb_http::StatusCallback = Arc::new(move |st| {
                    let _ = handle.emit(http_api::HTTP_STATUS_EVENT, st);
                });
                let cp: Arc<dyn ControlPlane> = rt.clone();
                let provider: Arc<dyn zerorgb_http::ProfileProvider> =
                    Arc::new(http_api::AppProfiles(app.handle().clone()));
                let info = zerorgb_http::ServerInfo::detect(env!("CARGO_PKG_VERSION"));
                tauri::async_runtime::block_on(async move {
                    zerorgb_http::HttpServerHandle::start(
                        http_cfg,
                        token,
                        cp,
                        Some(provider),
                        info,
                        Some(on_status),
                    )
                })
            });
            let openrgb_cfg = profiles.openrgb_config();
            let openrgb = runtime.as_ref().map(|rt| {
                let h_status = app.handle().clone();
                let h_clients = app.handle().clone();
                let on_status: zerorgb_openrgb::StatusCallback = Arc::new(move |st| {
                    let _ = h_status.emit(openrgb::OPENRGB_STATUS_EVENT, st);
                });
                let on_clients: zerorgb_openrgb::ClientsCallback = Arc::new(move |list| {
                    let _ = h_clients.emit(openrgb::OPENRGB_CLIENTS_EVENT, list);
                });
                let cp: Arc<dyn ControlPlane> = rt.clone();
                let provider: Arc<dyn zerorgb_openrgb::ProfileProvider> =
                    Arc::new(openrgb::AppProfiles(app.handle().clone()));
                tauri::async_runtime::block_on(async move {
                    zerorgb_openrgb::OpenRgbServerHandle::start(
                        openrgb_cfg,
                        cp,
                        Some(provider),
                        Some(on_status),
                        Some(on_clients),
                    )
                })
            });
            let built_in_widgets = zerorgb_html::example_widgets()
                .into_iter()
                .filter_map(|w| {
                    zerorgb_html::load_example_widget(w.id).map(|pkg| {
                        zerorgb_store::BuiltInPackage {
                            id: pkg.manifest.id,
                            version: pkg.manifest.version,
                        }
                    })
                })
                .collect();
            let built_in_designs = commands::canvases::built_in_design_packages();
            app.manage(commands::store::StoreState(Arc::new(
                zerorgb_store::Store::new(
                    zerorgb_store::StoreConfig::from_env(
                        env!("CARGO_PKG_VERSION"),
                        zerorgb_plugin_host::HOST_API_VERSION,
                    )
                    .with_built_ins(built_in_widgets, built_in_designs),
                ),
            )));
            app.manage(commands::app_update::AppUpdateState::default());
            let has_runtime = runtime.is_some();
            app.manage(AppState {
                runtime,
                startup_error,
                profiles,
                auto_profile: auto_profile.clone(),
                mqtt,
                http,
                openrgb,
                apply_depth: std::sync::atomic::AtomicUsize::new(0),
            });

            if has_runtime {
                auto_profile.sync_rules(app.handle(), auto_rules);
            }

            system::build_tray(app, locale.as_deref())?;
            spawn_startup_checks(app.handle().clone());
            if !minimized {
                system::open_window(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build tauri app")
        .run(|app, ev| match ev {
            // Keep running in the tray when the last window is destroyed.
            RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
                api.prevent_exit();
            }
            RunEvent::Exit => {
                if let Some(st) = app.try_state::<AppState>() {
                    let _ = st.profiles.flush();
                }
                system::shutdown_services(app);
            }
            _ => {}
        });
}
