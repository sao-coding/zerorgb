//! `zerorgb daemon` runner.

use crate::platform;
use clap::Args;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::sync::broadcast;
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Event, Origin, Query, Response};
use zerorgb_pipe::{PipeOptions, PipeServer};
use zerorgb_runtime::{Runtime, RuntimeConfig};
use zerorgb_service::{
    AppPaths, KeyringWithFileFallback, NoopForegroundWatcher, PlatformCapabilities, ProfileService,
    ProfileStore, SecretStore, ServiceOptions, SystemDisplayPowerWatcher,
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

    let tokio_rt = match tokio::runtime::Builder::new_multi_thread()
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
    match tokio_rt.block_on(run_with_shutdown(
        paths,
        rt_config,
        pipe_name,
        allow_group,
        platform::wait_for_shutdown_signal(),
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

fn headless_capabilities() -> PlatformCapabilities {
    let rt_caps = zerorgb_runtime::capabilities();
    PlatformCapabilities {
        screen_capture: rt_caps.screen_capture,
        audio_capture: rt_caps.audio_capture,
        video_transcode: rt_caps.video_transcode,
        ..PlatformCapabilities::default()
    }
}

struct UnavailableControlPlane {
    startup_error: Option<String>,
    events: broadcast::Sender<Event>,
}

impl UnavailableControlPlane {
    fn new(startup_error: Option<String>) -> Self {
        let (events, _) = broadcast::channel(8);
        Self {
            startup_error,
            events,
        }
    }

    fn err(&self) -> ApiError {
        ApiError::with_key(
            ErrorCode::Internal,
            "errors.runtime.unavailable",
            self.startup_error
                .clone()
                .unwrap_or_else(|| "runtime not running".into()),
        )
    }
}

impl ControlPlane for UnavailableControlPlane {
    fn execute(&self, _cmd: Command, _origin: Origin) -> Result<(), ApiError> {
        Err(self.err())
    }

    fn query(&self, _q: Query) -> Result<Response, ApiError> {
        Err(self.err())
    }

    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
}

fn exe_plugins_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("plugins")))
}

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
    run_with_runtime_result(
        paths,
        Runtime::start(rt_config).map_err(|e| format!("{e:#}")),
        pipe_name,
        allow_group,
        shutdown,
        None,
    )
    .await
}

async fn run_with_runtime_result<F>(
    paths: AppPaths,
    runtime_res: Result<Arc<Runtime>, String>,
    pipe_name: String,
    allow_group: bool,
    shutdown: F,
    on_started: Option<tokio::sync::oneshot::Sender<Arc<ProfileService>>>,
) -> Result<(), String>
where
    F: Future<Output = ()>,
{
    // Claim the local control pipe first so a second daemon/desktop app never touches devices.
    let pipe_server = PipeServer::bind_with_options(&pipe_name, PipeOptions { allow_group })
        .await
        .map_err(|e| format_bind_error(&pipe_name, &e))?;

    let (runtime, startup_error) = match runtime_res {
        Ok(rt) => (Some(rt), None),
        Err(msg) => {
            tracing::error!("runtime failed to start: {msg}");
            (None, Some(msg))
        }
    };

    let secrets: Arc<dyn SecretStore> = Arc::new(KeyringWithFileFallback::from_paths(&paths));
    let profiles = Arc::new(ProfileStore::from_paths(&paths, secrets));
    let service = ProfileService::start_with_options(
        paths,
        runtime.clone(),
        startup_error.clone(),
        profiles,
        Arc::new(NoopForegroundWatcher),
        Arc::new(SystemDisplayPowerWatcher::new()),
        platform::session_lock_watcher(),
        headless_capabilities(),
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

    let cp: Arc<dyn ControlPlane> = match &runtime {
        Some(rt) => Arc::clone(rt) as Arc<dyn ControlPlane>,
        None => Arc::new(UnavailableControlPlane::new(startup_error)),
    };
    let pipe_task = tokio::spawn(async move {
        if let Err(e) = pipe_server.serve(cp).await {
            tracing::error!("pipe server stopped: {e}");
        }
    });

    tokio::select! {
        () = shutdown => {}
        () = service.wait_for_shutdown_request() => {}
    }
    tracing::info!("shutting down zerorgb daemon");

    pipe_task.abort();
    let _ = pipe_task.await;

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
    use std::time::Duration;
    use tokio::sync::Notify;
    use zerorgb_api::{Command, Query, Response, Target};
    use zerorgb_core::lighting::LightingMode;
    use zerorgb_core::Rgb;
    use zerorgb_pipe::{PipeClient, CLI_CLIENT_NAME};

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

        let Response::Status(status) = client.query(Query::Status).await.unwrap().unwrap() else {
            panic!("expected status");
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
            run_with_runtime_result(
                paths,
                Err("simulated driver init failure".into()),
                pipe_clone,
                false,
                std::future::pending(),
                Some(started_tx),
            )
            .await
        });

        let service = started_rx.await.unwrap();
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
}
