//! `zerorgb daemon` runner.

use crate::platform;
use clap::Args;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::sync::broadcast;
use zerorgb_api::{ApiError, Command, ControlPlane, Event, Origin, Query, Response};
use zerorgb_pipe::{AppEventFrame, PipeOptions, PipeServer};
use zerorgb_runtime::{Runtime, RuntimeConfig};
use zerorgb_service::{
    AppEvent, AppPaths, DisplayPowerWatcher, ForegroundWatcher, KeyringWithFileFallback,
    PlatformCapabilities, ProfileService, ProfileStore, SecretStore, ServiceOptions,
    SessionLockWatcher,
};

#[derive(Args)]
pub struct DaemonArgs {
    /// Override configuration and state directory (isolates config, plugins, profiles, logs).
    #[arg(long, value_name = "DIR")]
    pub config_dir: Option<PathBuf>,
}

const DEFAULT_LOG_FILTER: &str = "warn,zerorgb=info,zerorgb_api=info,zerorgb_core=info,\
zerorgb_display=info,zerorgb_engine=info,zerorgb_http=info,zerorgb_mqtt=info,\
zerorgb_nvapi_i2c=info,zerorgb_openrgb=info,zerorgb_pipe=info,zerorgb_plugin=info,\
zerorgb_plugin_host=info,zerorgb_ram=info,zerorgb_runtime=info,zerorgb_service=info,\
zerorgb_store=info,zerorgb_transport=info,zbus=error";

fn init_logging(paths: &AppPaths) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG_FILTER));
    let stderr_layer = fmt::layer().with_writer(std::io::stderr).with_ansi(false);

    let file_layer_and_guard = std::fs::create_dir_all(&paths.log_dir)
        .ok()
        .and_then(|()| {
            tracing_appender::rolling::Builder::new()
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("zerorgb.log")
                .max_log_files(7)
                .build(&paths.log_dir)
                .ok()
        })
        .map(|appender| {
            let (writer, guard) = tracing_appender::non_blocking::NonBlockingBuilder::default()
                .buffered_lines_limit(1024)
                .finish(appender);
            (fmt::layer().with_writer(writer).with_ansi(false), guard)
        });

    if let Some((file_layer, guard)) = file_layer_and_guard {
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(stderr_layer)
            .with(file_layer)
            .try_init();
        Some(guard)
    } else {
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(stderr_layer)
            .try_init();
        None
    }
}

pub fn run(args: DaemonArgs, pipe: String, pipe_is_default: bool) -> ExitCode {
    let paths = platform::resolve_daemon_paths(args.config_dir);
    let _log_guard = init_logging(&paths);
    let (pipe_name, allow_group) = platform::resolve_daemon_pipe(&pipe, pipe_is_default);

    tracing::info!(
        "zerorgb daemon {} starting (pid {}, config_dir={})",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        paths.config_dir.display()
    );

    // The async side only serves the pipe, the tray and the watchers; device work has its own
    // threads. One worker per CPU core would only add idle threads.
    let tokio_rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: cannot start async runtime: {e}");
            return ExitCode::from(1);
        }
    };

    let rt_config = RuntimeConfig::from_paths(&paths).with_exe_plugins_dir();
    match tokio_rt.block_on(run_with_runtime_start(
        paths,
        move || Runtime::start(rt_config).map_err(|e| format!("{e:#}")),
        pipe_name,
        allow_group,
        platform::wait_for_shutdown_signal(),
        None,
        cfg!(feature = "tray"),
    )) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn format_bind_error(pipe_name: &str, err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied => {
            format!("another zerorgb instance is already running on {pipe_name} ({err})")
        }
        _ => format!("cannot bind control pipe {pipe_name}: {err}"),
    }
}

struct DaemonEnv {
    foreground: Arc<dyn ForegroundWatcher>,
    display_power: Arc<dyn DisplayPowerWatcher>,
    session_lock: Arc<dyn SessionLockWatcher>,
    capabilities: PlatformCapabilities,
}

#[cfg(feature = "desktop")]
fn watchers_and_capabilities() -> DaemonEnv {
    let rt_caps = zerorgb_runtime::capabilities();
    DaemonEnv {
        foreground: Arc::new(zerorgb_service::DesktopForegroundWatcher),
        display_power: Arc::new(zerorgb_service::DesktopDisplayPowerWatcher::default()),
        session_lock: Arc::new(zerorgb_service::DesktopSessionLockWatcher::default()),
        capabilities: PlatformCapabilities {
            elevation: platform::ELEVATION_SUPPORTED,
            pawnio: platform::PAWNIO_SUPPORTED,
            foreground_helper: platform::FOREGROUND_HELPER_SUPPORTED,
            auto_profile: true,
            tray: cfg!(feature = "tray"),
            screen_capture: rt_caps.screen_capture,
            audio_capture: rt_caps.audio_capture,
            video_transcode: rt_caps.video_transcode,
            ..PlatformCapabilities::default()
        },
    }
}

#[cfg(not(feature = "desktop"))]
fn watchers_and_capabilities() -> DaemonEnv {
    let rt_caps = zerorgb_runtime::capabilities();
    DaemonEnv {
        foreground: Arc::new(zerorgb_service::NoopForegroundWatcher),
        display_power: Arc::new(zerorgb_service::SystemDisplayPowerWatcher::new()),
        session_lock: platform::session_lock_watcher(),
        capabilities: PlatformCapabilities {
            tray: cfg!(feature = "tray"),
            screen_capture: rt_caps.screen_capture,
            audio_capture: rt_caps.audio_capture,
            video_transcode: rt_caps.video_transcode,
            ..PlatformCapabilities::default()
        },
    }
}

fn app_event_to_frame(ev: &AppEvent) -> Option<AppEventFrame> {
    let value = serde_json::to_value(ev).ok()?;
    serde_json::from_value(value).ok()
}

fn subscribe_app_event_frames(svc: &Arc<ProfileService>) -> broadcast::Receiver<AppEventFrame> {
    let (mut rx, replay) = svc.subscribe_events_with_replay();
    let (tx, frame_rx) = broadcast::channel(256);
    for ev in &replay {
        if let Some(frame) = app_event_to_frame(ev) {
            let _ = tx.send(frame);
        }
    }
    let svc_ref = Arc::clone(svc);
    tokio::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                res = rx.recv() => match res {
                    Ok(ev) => {
                        if let Some(frame) = app_event_to_frame(&ev) {
                            if tx.send(frame).is_err() {
                                break;
                            }
                        }
                    }
                    Err(RecvError::Lagged(n)) => {
                        tracing::warn!("app event forwarder lagged, dropped {n} event(s)");
                    }
                    Err(RecvError::Closed) => break,
                },
                _ = tick.tick() => {
                    if tx.receiver_count() == 0 || svc_ref.is_shutdown_requested() {
                        break;
                    }
                }
            }
        }
    });
    frame_rx
}

async fn wait_for_pipe_shutdown(rx: &mut tokio::sync::watch::Receiver<bool>) {
    while !*rx.borrow_and_update() {
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

struct ServiceControlPlane(Arc<ProfileService>);

impl ControlPlane for ServiceControlPlane {
    fn execute(&self, cmd: Command, origin: Origin) -> Result<(), ApiError> {
        self.0.execute(cmd, origin)
    }

    fn query(&self, q: Query) -> Result<Response, ApiError> {
        self.0.query(q)
    }

    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.subscribe_runtime_events()
    }
}

fn exe_plugins_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("plugins")))
}

#[cfg(test)]
pub async fn run_with_shutdown<F>(
    paths: AppPaths,
    rt_config: RuntimeConfig,
    pipe_name: String,
    allow_group: bool,
    shutdown: F,
) -> Result<(), String>
where
    F: Future<Output = ()>,
{
    run_with_runtime_start(
        paths,
        move || Runtime::start(rt_config).map_err(|e| format!("{e:#}")),
        pipe_name,
        allow_group,
        shutdown,
        None,
        false,
    )
    .await
}

async fn run_with_runtime_start<F, R>(
    paths: AppPaths,
    start_runtime: R,
    pipe_name: String,
    allow_group: bool,
    shutdown: F,
    on_started: Option<tokio::sync::oneshot::Sender<Arc<ProfileService>>>,
    enable_tray: bool,
) -> Result<(), String>
where
    F: Future<Output = ()>,
    R: FnOnce() -> Result<Arc<Runtime>, String> + Send + 'static,
{
    // Claim the local control pipe first so a second daemon/desktop app never touches devices.
    let pipe_server = PipeServer::bind_with_options(&pipe_name, PipeOptions { allow_group })
        .await
        .map_err(|e| format_bind_error(&pipe_name, &e))?;
    platform::notify_ready();
    crate::leftovers::remove_in_background(&paths.store_dir);

    let secrets: Arc<dyn SecretStore> = Arc::new(KeyringWithFileFallback::from_paths(&paths));
    let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
    let DaemonEnv {
        foreground,
        display_power,
        session_lock,
        capabilities,
    } = watchers_and_capabilities();
    let service = ProfileService::start_deferred(
        paths,
        profiles,
        foreground,
        display_power,
        session_lock,
        capabilities,
        ServiceOptions {
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            exe_plugins_dir: exe_plugins_dir(),
            broker_executable: std::env::current_exe().ok(),
            start_http: true,
            ..Default::default()
        },
    );

    if let Some(tx) = on_started {
        let _ = tx.send(Arc::clone(&service));
    }

    let cp: Arc<dyn ControlPlane> = Arc::new(ServiceControlPlane(Arc::clone(&service)));
    let mut pipe_shutdown_rx = pipe_server.shutdown_rx();
    let svc_rpc = Arc::clone(&service);
    let svc_events = Arc::clone(&service);
    let pipe_server = pipe_server
        .with_async_call_handler(move |method, params, origin| {
            let svc = Arc::clone(&svc_rpc);
            async move { zerorgb_service::rpc::dispatch(&svc, &method, params, origin).await }
        })
        .with_app_event_subscriber(move || subscribe_app_event_frames(&svc_events));
    #[cfg(feature = "tray")]
    let ui_subscribers = pipe_server.ui_subscriber_count();
    let pipe_task = tokio::spawn(async move {
        if let Err(e) = pipe_server.serve(cp).await {
            tracing::error!("pipe server stopped: {e}");
        }
    });

    #[cfg(feature = "tray")]
    let tray_handle = if enable_tray {
        Some(crate::tray::TrayHandle::start(Arc::clone(&service), ui_subscribers).await)
    } else {
        None
    };
    #[cfg(not(feature = "tray"))]
    let _ = enable_tray;

    let svc_rt = Arc::clone(&service);
    let rt_init = tokio::task::spawn_blocking(start_runtime);
    let attach_task = tokio::spawn(async move {
        let res = match rt_init.await {
            Ok(r) => r,
            Err(e) => Err(format!("runtime startup task panicked: {e}")),
        };
        svc_rt.attach_runtime(res);
    });

    tokio::select! {
        () = shutdown => {}
        () = service.wait_for_shutdown_request() => {}
        () = wait_for_pipe_shutdown(&mut pipe_shutdown_rx) => {
            tracing::info!("received Shutdown RPC over pipe");
        }
    }
    tracing::info!("shutting down zerorgb daemon");

    // Notify subscribed desktop UIs that the daemon is intentionally shutting down (e.g. tray
    // Quit / Shutdown RPC) and allow a brief window for the frame to flush over the pipe.
    service.emit(AppEvent::DaemonShutdown);
    if service.event_sender().receiver_count() > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    }

    pipe_task.abort();
    let _ = pipe_task.await;

    #[cfg(feature = "tray")]
    if let Some(tray) = tray_handle {
        tray.shutdown().await;
    }

    service.request_shutdown();
    if attach_task.is_finished() {
        let _ = attach_task.await;
    }
    let runtime = service.current_runtime();
    let _ = tokio::task::spawn_blocking(move || {
        service.shutdown();
        if let Some(rt) = runtime {
            rt.shutdown();
        }
    })
    .await;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;
    use tokio::sync::Notify;
    use zerorgb_api::{Command, ErrorCode, Query, Response, Target};
    use zerorgb_core::lighting::LightingMode;
    use zerorgb_core::Rgb;
    use zerorgb_pipe::{PipeClient, CLI_CLIENT_NAME, UI_CLIENT_NAME};
    use zerorgb_service::StoreSummaryPayload;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "zerorgb-daemon-{tag}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn daemon_starts_serves_demo_device_blocks_duplicate_and_shuts_down_cleanly() {
        let dir = TempDir::new("smoke-dir");
        let paths = AppPaths::with_config_dir(&dir.0);
        let rt_cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path: paths.state_file(),
            cache_dir: Some(paths.cache_dir.clone()),
            widgets_dir: Some(paths.widgets_dir.clone()),
            bin_dir: Some(paths.bin_dir.clone()),
            dump_frames_dir: Some(paths.dump_frames_dir.clone()),
            screencast_tokens_path: Some(paths.screencast_tokens_file()),
            enable_hidapi: false,
            enable_usb: false,
            enable_gpu_i2c: false,
            enable_serial: false,
            enable_smbus_ram: false,
            enable_mobo_fans: false,
            enable_virtual_demo: true,
        };
        let pipe = platform::test_pipe_name("smoke");
        let stop = Arc::new(Notify::new());
        let stop_wait = Arc::clone(&stop);
        let pipe_clone = pipe.clone();
        let paths_clone = paths.clone();

        let daemon_task = tokio::spawn(async move {
            run_with_shutdown(paths_clone, rt_cfg, pipe_clone, false, async move {
                stop_wait.notified().await;
            })
            .await
        });

        // Connect as a CLI client over the local pipe.
        let client = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                match PipeClient::connect(&pipe, CLI_CLIENT_NAME).await {
                    Ok(c) => break c,
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(e) => panic!("daemon pipe did not come up: {e}"),
                }
            }
        };

        let status = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                match client.query(Query::Status).await.unwrap() {
                    Ok(Response::Status(s)) => break s,
                    Ok(_) => panic!("expected status"),
                    Err(e)
                        if e.key.as_deref() == Some("errors.daemon.starting")
                            && tokio::time::Instant::now() < deadline =>
                    {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(e) => panic!("expected status or starting state, got {e:?}"),
                }
            }
        };
        assert_eq!(status.version, env!("CARGO_PKG_VERSION"));

        // Wait briefly for the virtual demo device to appear.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let devices = loop {
            let Response::Devices(devs) = client.query(Query::Devices).await.unwrap().unwrap()
            else {
                panic!("expected devices");
            };
            if !devs.is_empty() || tokio::time::Instant::now() >= deadline {
                break devs;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert!(
            !devices.is_empty(),
            "expected virtual demo device from examples/plugins"
        );

        // Execute a lighting change so user state and profile config are dirtied and flushed.
        client
            .execute(Command::SetLighting {
                target: Target::All,
                mode: LightingMode::Static {
                    color: Rgb::new(0, 128, 255),
                },
                ttl_secs: None,
            })
            .await
            .unwrap()
            .unwrap();
        // The change reaches the profile store through the runtime event stream and is saved
        // after a debounce; on a slow runner it may not have arrived yet when shutdown starts.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !paths.config_file().is_file() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // A second daemon on the same pipe must refuse to start.
        let dup_err = run_with_shutdown(
            paths.clone(),
            RuntimeConfig {
                state_path: paths.state_file(),
                ..Default::default()
            },
            pipe.clone(),
            false,
            std::future::pending(),
        )
        .await
        .unwrap_err();
        assert!(dup_err.contains("already running"), "{dup_err}");

        drop(client);
        stop.notify_one();
        daemon_task.await.unwrap().unwrap();

        // State and config files were flushed to --config-dir on shutdown and pipe is closed.
        assert!(paths.state_file().is_file());
        assert!(paths.config_file().is_file());
        assert!(PipeClient::connect(&pipe, CLI_CLIENT_NAME).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn daemon_stays_alive_with_startup_error_when_runtime_fails() {
        let dir = TempDir::new("startup-err");
        let paths = AppPaths::with_config_dir(&dir.0);
        let pipe = platform::test_pipe_name("startup-err");
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let pipe_clone = pipe.clone();

        let daemon_task = tokio::spawn(async move {
            run_with_runtime_start(
                paths,
                || Err("simulated driver init failure".into()),
                pipe_clone,
                false,
                std::future::pending(),
                Some(started_tx),
                false,
            )
            .await
        });

        let service = started_rx.await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !service.daemon_status().ready {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            service.startup_error().as_deref(),
            Some("simulated driver init failure")
        );
        assert!(service.store_get_settings().configured);

        let client = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                match PipeClient::connect(&pipe, CLI_CLIENT_NAME).await {
                    Ok(c) => break c,
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(e) => panic!("daemon pipe did not come up: {e}"),
                }
            }
        };

        let err = client.query(Query::Devices).await.unwrap().unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert_eq!(err.key.as_deref(), Some("errors.runtime.unavailable"));
        assert!(err.message.contains("simulated driver init failure"));

        drop(client);
        service.request_shutdown();
        daemon_task.await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn daemon_serves_rpc_replays_store_summary_streams_app_events_and_shuts_down() {
        let dir = TempDir::new("rpc-e2e");
        let paths = AppPaths::with_config_dir(&dir.0);
        let rt_cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path: paths.state_file(),
            cache_dir: Some(paths.cache_dir.clone()),
            widgets_dir: Some(paths.widgets_dir.clone()),
            bin_dir: Some(paths.bin_dir.clone()),
            dump_frames_dir: Some(paths.dump_frames_dir.clone()),
            screencast_tokens_path: Some(paths.screencast_tokens_file()),
            enable_hidapi: false,
            enable_usb: false,
            enable_gpu_i2c: false,
            enable_serial: false,
            enable_smbus_ram: false,
            enable_mobo_fans: false,
            enable_virtual_demo: true,
        };
        let pipe = platform::test_pipe_name("rpc-e2e");
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let pipe_clone = pipe.clone();
        let paths_clone = paths.clone();

        let daemon_task = tokio::spawn(async move {
            run_with_runtime_start(
                paths_clone,
                move || Runtime::start(rt_cfg).map_err(|e| format!("{e:#}")),
                pipe_clone,
                false,
                std::future::pending(),
                Some(started_tx),
                false,
            )
            .await
        });

        let service = started_rx.await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !service.daemon_status().ready {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Emit a startup StoreUpdates summary before the UI connects so replay is exercised.
        service.emit(AppEvent::StoreUpdates(StoreSummaryPayload {
            updates: 2,
            recommendations: 1,
        }));

        let connect_ui = || async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                match PipeClient::connect(&pipe, UI_CLIENT_NAME).await {
                    Ok(c) => return c,
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(e) => panic!("daemon pipe did not come up: {e}"),
                }
            }
        };

        let rpc_client = connect_ui().await;
        let event_client = connect_ui().await;
        let mut app_events = event_client.subscribe_app_events().await.unwrap();

        // First frame replayed to the new subscriber must be the cached StoreUpdates summary.
        let replayed = tokio::time::timeout(Duration::from_secs(3), app_events.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(replayed.event, "store_updates");
        assert_eq!(replayed.data, json!({ "updates": 2, "recommendations": 1 }));

        // Call RPC methods over the real pipe.
        let status = rpc_client
            .call("query", json!({ "q": Query::Status }))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status["data"]["version"], env!("CARGO_PKG_VERSION"));

        // Wait briefly for the virtual demo device so execute(SetLighting) updates real state.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let devs = rpc_client
                .call("query", json!({ "q": Query::Devices }))
                .await
                .unwrap()
                .unwrap();
            if devs["data"].as_array().is_some_and(|a| !a.is_empty())
                || tokio::time::Instant::now() >= deadline
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        rpc_client
            .call(
                "execute",
                json!({
                    "cmd": Command::SetLighting {
                        target: Target::All,
                        mode: LightingMode::Static {
                            color: Rgb::new(10, 20, 30),
                        },
                        ttl_secs: None,
                    }
                }),
            )
            .await
            .unwrap()
            .unwrap();

        let saved = rpc_client
            .call("profile_save", json!({ "name": "Gaming" }))
            .await
            .unwrap()
            .unwrap();
        let saved_id = saved["id"].as_str().unwrap().to_owned();
        assert_eq!(saved["name"], "Gaming");

        let active = rpc_client
            .call("profile_active", serde_json::Value::Null)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active, json!(saved_id));

        // UI origin is permitted to disable the HTTP API.
        let http_info = rpc_client
            .call(
                "set_http_api_config",
                json!({
                    "config": {
                        "enabled": false,
                        "port": 6743,
                        "allow_lan": false,
                        "allowed_origins": []
                    }
                }),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(http_info["config"]["enabled"], false);

        // Wait for the live ProfilesChanged AppEvent caused by profile_save.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut saw_profile_event = false;
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if let Ok(Ok(Some(frame))) = tokio::time::timeout(remaining, app_events.next()).await {
                if frame.event == "profiles_changed" && frame.data["active"] == json!(saved_id) {
                    saw_profile_event = true;
                    break;
                }
            }
        }
        assert!(
            saw_profile_event,
            "expected live profiles_changed AppEvent over pipe"
        );

        // Shutdown RPC emits DaemonShutdown on SubscribeAppEvents, stops the daemon, and closes the pipe.
        rpc_client.shutdown().await.unwrap().unwrap();
        let mut saw_daemon_shutdown = false;
        let shutdown_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < shutdown_deadline {
            let remaining =
                shutdown_deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(remaining, app_events.next()).await {
                Ok(Ok(Some(frame))) if frame.event == "daemon_shutdown" => {
                    saw_daemon_shutdown = true;
                    break;
                }
                Ok(Ok(Some(_))) => {}
                _ => break,
            }
        }
        assert!(
            saw_daemon_shutdown,
            "expected daemon_shutdown AppEvent over pipe before EOF"
        );
        drop(rpc_client);
        drop(app_events);
        drop(event_client);

        tokio::time::timeout(Duration::from_secs(5), daemon_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(paths.state_file().is_file());
        assert!(paths.config_file().is_file());
        assert!(PipeClient::connect(&pipe, CLI_CLIENT_NAME).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pipe_is_bound_before_runtime_start_and_serves_starting_state_until_ready() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = TempDir::new("deferred-start");
        let paths = AppPaths::with_config_dir(&dir.0);
        let pipe = platform::test_pipe_name("deferred-start");
        let rt_cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path: paths.state_file(),
            cache_dir: Some(paths.cache_dir.clone()),
            widgets_dir: Some(paths.widgets_dir.clone()),
            bin_dir: Some(paths.bin_dir.clone()),
            dump_frames_dir: Some(paths.dump_frames_dir.clone()),
            screencast_tokens_path: Some(paths.screencast_tokens_file()),
            enable_hidapi: false,
            enable_usb: false,
            enable_gpu_i2c: false,
            enable_serial: false,
            enable_smbus_ram: false,
            enable_mobo_fans: false,
            enable_virtual_demo: true,
        };

        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let pipe_clone = pipe.clone();
        let paths_clone = paths.clone();

        let daemon_task = tokio::spawn(async move {
            run_with_runtime_start(
                paths_clone,
                move || {
                    let _ = release_rx.recv();
                    Runtime::start(rt_cfg).map_err(|e| format!("{e:#}"))
                },
                pipe_clone,
                false,
                std::future::pending(),
                Some(started_tx),
                false,
            )
            .await
        });

        let service = started_rx.await.unwrap();

        // While Runtime::start is still blocked, the pipe already accepts Hello and metadata RPCs.
        let connect_ui = || async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                match PipeClient::connect(&pipe, UI_CLIENT_NAME).await {
                    Ok(c) => return c,
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(e) => panic!("daemon pipe did not bind before runtime start: {e}"),
                }
            }
        };

        let rpc_client = connect_ui().await;
        let event_client = connect_ui().await;
        let mut app_events = event_client.subscribe_app_events().await.unwrap();

        let status = rpc_client
            .call("daemon_status", serde_json::Value::Null)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            status,
            json!({ "ready": false, "starting": true, "startup_error": null })
        );

        // Runtime calls while starting return errors.daemon.starting instead of hanging.
        let q_err = rpc_client.query(Query::Devices).await.unwrap().unwrap_err();
        assert_eq!(q_err.key.as_deref(), Some("errors.daemon.starting"));
        let rpc_err = rpc_client
            .call("query", json!({ "q": Query::Devices }))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(rpc_err.key.as_deref(), Some("errors.daemon.starting"));

        // A second daemon launched now fails on the pipe without ever running its start_runtime.
        let second_started_runtime = Arc::new(AtomicBool::new(false));
        let spy = Arc::clone(&second_started_runtime);
        let dup_err = run_with_runtime_start(
            paths.clone(),
            move || {
                spy.store(true, Ordering::Release);
                Err("should not run".into())
            },
            pipe.clone(),
            false,
            std::future::pending(),
            None,
            false,
        )
        .await
        .unwrap_err();
        assert!(dup_err.contains("already running"), "{dup_err}");
        assert!(!second_started_runtime.load(Ordering::Acquire));

        // Release Runtime::start and expect the daemon_ready AppEvent + working queries.
        release_tx.send(()).unwrap();
        let ready_frame = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match app_events.next().await {
                    Ok(Some(f)) if f.event == "daemon_ready" => return f,
                    Ok(Some(_)) => {}
                    other => panic!("unexpected app_events item: {other:?}"),
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(
            ready_frame.data,
            json!({ "ready": true, "starting": false, "startup_error": null })
        );

        let status_after = rpc_client
            .call("daemon_status", serde_json::Value::Null)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            status_after,
            json!({ "ready": true, "starting": false, "startup_error": null })
        );
        assert!(rpc_client.query(Query::Devices).await.unwrap().is_ok());

        drop(rpc_client);
        drop(app_events);
        drop(event_client);
        service.request_shutdown();
        daemon_task.await.unwrap().unwrap();
    }
}
