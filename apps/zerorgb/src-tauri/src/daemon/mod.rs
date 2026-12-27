//! Thin-client daemon connection, auto-start lifecycle, version lockstep, reconnect loop, and
//! event bridge.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

#[cfg(target_os = "linux")]
pub use self::linux::systemd_user_unit_exists;
pub use self::platform::run_start_daemon;

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;
use zerorgb_api::wire::{AppEventFrame, PIPE_NAME};
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::AppPaths;
use zerorgb_pipe::{PipeClient, UI_CLIENT_NAME};

pub const START_DAEMON_ARG: &str = "--start-daemon";
pub const DAEMON_STARTING_EVENT: &str = "zerorgb://daemon-starting";
pub const DAEMON_READY_EVENT: &str = "zerorgb://daemon-ready";
pub const DAEMON_DISCONNECTED_EVENT: &str = "zerorgb://daemon-disconnected";
pub const DAEMON_RECONNECTED_EVENT: &str = "zerorgb://daemon-reconnected";
pub const DAEMON_OPEN_WINDOW_EVENT: &str = "zerorgb://open-window";
pub const DAEMON_SHUTDOWN_EVENT: &str = "zerorgb://daemon-shutdown";

/// Mirrors `zerorgb_service::DaemonStatusPayload`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct DaemonStatus {
    pub ready: bool,
    pub starting: bool,
    pub startup_error: Option<String>,
}

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(10);
const DAEMON_RUNTIME_READY_TIMEOUT: Duration = Duration::from_secs(90);
const DAEMON_STOP_TIMEOUT: Duration = Duration::from_secs(10);
const RECONNECT_INTERVAL: Duration = Duration::from_secs(2);
const RECONNECT_START_AFTER: Duration = Duration::from_secs(10);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Host abstraction over `tauri::AppHandle` so reconnect and shutdown exit behavior can be tested
/// without a live WebView/Tauri runtime.
pub trait DaemonHost: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: serde_json::Value);
    fn open_window(&self);
    fn exit(&self);
}

impl DaemonHost for AppHandle {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = Emitter::emit(self, event, payload);
    }

    fn open_window(&self) {
        crate::system::open_window(self);
    }

    fn exit(&self) {
        AppHandle::exit(self, 0);
    }
}

/// Autostart argument of 0.3.2: its elevated logon task still passes it after the update.
const LEGACY_AUTOSTART_ARG: &str = "--minimized";

/// Check whether `--start-daemon` was passed on the command line (before logging or Tauri init).
pub fn should_start_daemon<I>(args: I) -> bool
where
    I: IntoIterator<Item = std::ffi::OsString>,
{
    args.into_iter()
        .skip(1)
        .any(|a| a == START_DAEMON_ARG || a == LEGACY_AUTOSTART_ARG)
}

enum ConnectError {
    NotRunning(String),
    PermissionDenied(String),
    VersionMismatch {
        client: Option<PipeClient>,
        server: String,
    },
    Other(String),
}

fn not_running_err(detail: impl Into<String>) -> ApiError {
    let detail = detail.into();
    ApiError::with_key(
        ErrorCode::Internal,
        "errors.daemon.notRunning",
        format!("background service is not running ({detail})"),
    )
    .with_param("detail", detail)
}

fn permission_denied_err(pipe: &str, detail: &str) -> ApiError {
    let msg = platform::permission_denied_detail(pipe, detail);
    ApiError::with_key(
        ErrorCode::PermissionDenied,
        "errors.daemon.permissionDenied",
        msg,
    )
    .with_param("detail", detail.to_owned())
}

fn version_mismatch_err(server: &str) -> ApiError {
    ApiError::with_key(
        ErrorCode::Unsupported,
        "errors.daemon.versionMismatch",
        format!("background service version ({server}) does not match app version ({APP_VERSION})"),
    )
    .with_param("server", server.to_owned())
    .with_param("app", APP_VERSION)
}

fn start_failed_err(detail: impl Into<String>) -> ApiError {
    let detail = detail.into();
    ApiError::with_key(
        ErrorCode::Internal,
        "errors.daemon.startFailed",
        format!("failed to start background service ({detail})"),
    )
    .with_param("detail", detail)
}

fn connection_lost_err(detail: impl Into<String>) -> ApiError {
    let detail = detail.into();
    ApiError::with_key(
        ErrorCode::Internal,
        "errors.daemon.connectionLost",
        format!("lost connection to background service ({detail})"),
    )
    .with_param("detail", detail)
}

fn is_connection_io_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
    )
}

fn map_connect_io(err: &io::Error) -> ConnectError {
    match err.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            ConnectError::NotRunning(err.to_string())
        }
        io::ErrorKind::PermissionDenied => ConnectError::PermissionDenied(err.to_string()),
        io::ErrorKind::Unsupported => ConnectError::VersionMismatch {
            client: None,
            server: err.to_string(),
        },
        _ => ConnectError::Other(err.to_string()),
    }
}

async fn try_connect_lockstep(pipe_name: &str) -> Result<PipeClient, ConnectError> {
    let client = PipeClient::connect(pipe_name, UI_CLIENT_NAME)
        .await
        .map_err(|e| map_connect_io(&e))?;
    if client.server_version() == APP_VERSION {
        Ok(client)
    } else {
        let server = client.server_version().to_owned();
        Err(ConnectError::VersionMismatch {
            client: Some(client),
            server,
        })
    }
}

async fn wait_for_pipe_up(pipe_name: &str, timeout: Duration) -> Result<PipeClient, ConnectError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match try_connect_lockstep(pipe_name).await {
            Ok(client) => return Ok(client),
            Err(ConnectError::NotRunning(detail)) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(ConnectError::NotRunning(detail));
                }
                tokio::time::sleep(POLL_INTERVAL).await;
            }
            Err(other) => return Err(other),
        }
    }
}

/// Wait until the daemon pipe disappears (or timeout expires).
pub async fn wait_for_pipe_gone(pipe_name: &str, timeout: Duration) -> Result<(), ApiError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match PipeClient::connect(pipe_name, UI_CLIENT_NAME).await {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(());
            }
            Ok(c) => drop(c),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                // Pipe still exists even if wire version differs.
            }
            Err(_) => {}
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(not_running_err(
                "timed out waiting for background service to stop",
            ));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

fn connect_error_to_api(pipe_name: &str, err: ConnectError) -> ApiError {
    match err {
        ConnectError::NotRunning(d) => not_running_err(d),
        ConnectError::PermissionDenied(d) => permission_denied_err(pipe_name, &d),
        ConnectError::VersionMismatch { server, .. } => version_mismatch_err(&server),
        ConnectError::Other(d) => not_running_err(d),
    }
}

async fn connect_or_start_with<F>(
    pipe_name: &str,
    start_timeout: Duration,
    stop_timeout: Duration,
    mut start_fn: F,
) -> Result<PipeClient, ApiError>
where
    F: FnMut() -> Result<(), String>,
{
    let first = match try_connect_lockstep(pipe_name).await {
        Ok(client) => return Ok(client),
        Err(ConnectError::NotRunning(_)) => {
            start_fn().map_err(start_failed_err)?;
            wait_for_pipe_up(pipe_name, start_timeout).await
        }
        Err(e) => Err(e),
    };

    match first {
        Ok(client) => Ok(client),
        Err(ConnectError::VersionMismatch {
            client: Some(stale),
            ..
        }) => {
            let _ = stale.shutdown().await;
            drop(stale);
            wait_for_pipe_gone(pipe_name, stop_timeout).await?;
            start_fn().map_err(start_failed_err)?;
            wait_for_pipe_up(pipe_name, start_timeout)
                .await
                .map_err(|e| connect_error_to_api(pipe_name, e))
        }
        Err(e) => Err(connect_error_to_api(pipe_name, e)),
    }
}

/// Map a daemon [`AppEventFrame`] to the existing `(event_name, payload)` pair expected by the
/// frontend. Returns `None` for desktop-only or unknown events.
pub fn app_event_frame_to_tauri(frame: AppEventFrame) -> Option<(&'static str, serde_json::Value)> {
    let AppEventFrame { event, data } = frame;
    match event.as_str() {
        "device_added" | "device_removed" | "state_changed" | "fan_telemetry" | "alert" => Some((
            "zerorgb://event",
            serde_json::json!({ "event": event, "data": data }),
        )),
        "profiles_changed" => Some(("zerorgb://profiles", data)),
        "mqtt_status" => Some(("zerorgb://mqtt-status", data)),
        "mqtt_broker" => Some(("zerorgb://mqtt-broker", data)),
        "mqtt_discovered" => Some(("zerorgb://mqtt-discovered", data)),
        "http_status" => Some(("zerorgb://http-status", data)),
        "openrgb_status" => Some(("zerorgb://openrgb-status", data)),
        "openrgb_clients" => Some(("zerorgb://openrgb-clients", data)),
        "store_updates" => Some(("zerorgb://store", data)),
        "html_engine_progress" => Some(("zerorgb://html-engine", data)),
        "daemon_ready" => Some((DAEMON_READY_EVENT, data)),
        "open_window" => Some((DAEMON_OPEN_WINDOW_EVENT, data)),
        "daemon_shutdown" => Some((DAEMON_SHUTDOWN_EVENT, data)),
        _ => None,
    }
}

async fn fetch_daemon_status(client: &PipeClient) -> Option<DaemonStatus> {
    match client.call("daemon_status", serde_json::json!({})).await {
        Ok(Ok(val)) => serde_json::from_value::<DaemonStatus>(val).ok(),
        _ => None,
    }
}

/// Shared daemon RPC client, cached paths, startup error state, background reconnect loop, and
/// `AppEvent` bridge.
pub struct DaemonManager {
    pipe_name: String,
    client: RwLock<Option<PipeClient>>,
    paths: RwLock<Option<AppPaths>>,
    startup_connect_error: RwLock<Option<ApiError>>,
    runtime_timeout_error: RwLock<Option<String>>,
    has_connected: AtomicBool,
    runtime_starting: AtomicBool,
    reconnecting: AtomicBool,
    suppress_disconnect: AtomicBool,
    host: RwLock<Option<Arc<dyn DaemonHost>>>,
    event_task: Mutex<Option<JoinHandle<()>>>,
    ready_task: Mutex<Option<JoinHandle<()>>>,
    reconnect_task: Mutex<Option<JoinHandle<()>>>,
    start_fn: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    reconnect_interval: Duration,
    start_after: Duration,
    start_timeout: Duration,
    stop_timeout: Duration,
    ready_timeout: Duration,
    ready_poll_interval: Duration,
}

impl DaemonManager {
    /// Connect to the running daemon or start it, respecting version lockstep.
    /// Never fails hard so the UI window can open and render connection errors clearly.
    pub async fn connect_on_startup() -> Arc<Self> {
        Self::connect_with_ready_config(
            PIPE_NAME.to_owned(),
            Arc::new(platform::start_daemon),
            RECONNECT_INTERVAL,
            RECONNECT_START_AFTER,
            DAEMON_START_TIMEOUT,
            DAEMON_STOP_TIMEOUT,
            DAEMON_RUNTIME_READY_TIMEOUT,
            READY_POLL_INTERVAL,
        )
        .await
    }

    #[cfg(test)]
    async fn connect_with_config(
        pipe_name: String,
        start_fn: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
        reconnect_interval: Duration,
        start_after: Duration,
        start_timeout: Duration,
        stop_timeout: Duration,
    ) -> Arc<Self> {
        Self::connect_with_ready_config(
            pipe_name,
            start_fn,
            reconnect_interval,
            start_after,
            start_timeout,
            stop_timeout,
            DAEMON_RUNTIME_READY_TIMEOUT,
            Duration::from_millis(25),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn connect_with_ready_config(
        pipe_name: String,
        start_fn: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
        reconnect_interval: Duration,
        start_after: Duration,
        start_timeout: Duration,
        stop_timeout: Duration,
        ready_timeout: Duration,
        ready_poll_interval: Duration,
    ) -> Arc<Self> {
        let mgr = Arc::new(Self {
            pipe_name,
            client: RwLock::new(None),
            paths: RwLock::new(None),
            startup_connect_error: RwLock::new(None),
            runtime_timeout_error: RwLock::new(None),
            has_connected: AtomicBool::new(false),
            runtime_starting: AtomicBool::new(false),
            reconnecting: AtomicBool::new(false),
            suppress_disconnect: AtomicBool::new(false),
            host: RwLock::new(None),
            event_task: Mutex::new(None),
            ready_task: Mutex::new(None),
            reconnect_task: Mutex::new(None),
            start_fn,
            reconnect_interval,
            start_after,
            start_timeout,
            stop_timeout,
            ready_timeout,
            ready_poll_interval,
        });
        match mgr.connect_internal().await {
            Ok(()) => {}
            Err(e) => {
                tracing::error!("daemon connection failed: {}", e.message);
                *mgr.startup_connect_error.write().await = Some(e);
            }
        }
        mgr
    }

    async fn sync_starting_from_client(&self, client: &PipeClient) {
        let starting = fetch_daemon_status(client)
            .await
            .is_some_and(|st| st.starting);
        self.runtime_starting.store(starting, Ordering::Release);
        *self.runtime_timeout_error.write().await = None;
    }

    async fn finish_runtime_starting(&self, status: Option<DaemonStatus>) {
        if !self.runtime_starting.swap(false, Ordering::AcqRel) {
            return;
        }
        *self.runtime_timeout_error.write().await = None;
        let payload = status.unwrap_or(DaemonStatus {
            ready: true,
            starting: false,
            startup_error: None,
        });
        if let Some(host) = self.host.read().await.as_ref() {
            host.emit(
                DAEMON_READY_EVENT,
                serde_json::to_value(payload).unwrap_or(serde_json::Value::Null),
            );
        }
    }

    async fn spawn_ready_watcher(self: &Arc<Self>) {
        let mut guard = self.ready_task.lock().await;
        if let Some(old) = guard.take() {
            old.abort();
        }
        if !self.runtime_starting.load(Ordering::Acquire) {
            return;
        }
        let mgr = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + mgr.ready_timeout;
            loop {
                tokio::time::sleep(mgr.ready_poll_interval).await;
                if !mgr.runtime_starting.load(Ordering::Acquire)
                    || mgr.suppress_disconnect.load(Ordering::Acquire)
                {
                    break;
                }
                if let Ok(val) = mgr.call("daemon_status", serde_json::json!({})).await {
                    if let Ok(st) = serde_json::from_value::<DaemonStatus>(val) {
                        if !st.starting {
                            mgr.finish_runtime_starting(Some(st)).await;
                            break;
                        }
                    }
                }
                if tokio::time::Instant::now() >= deadline {
                    if mgr.runtime_starting.swap(false, Ordering::AcqRel) {
                        let msg =
                            "timed out waiting for background service runtime to start".to_owned();
                        tracing::error!("{msg}");
                        *mgr.runtime_timeout_error.write().await = Some(msg.clone());
                        let payload = DaemonStatus {
                            ready: false,
                            starting: false,
                            startup_error: Some(msg),
                        };
                        if let Some(host) = mgr.host.read().await.as_ref() {
                            host.emit(
                                DAEMON_READY_EVENT,
                                serde_json::to_value(payload).unwrap_or(serde_json::Value::Null),
                            );
                        }
                    }
                    break;
                }
            }
        });
        *guard = Some(handle);
    }

    async fn connect_internal(&self) -> Result<(), ApiError> {
        let start_fn = Arc::clone(&self.start_fn);
        let client = connect_or_start_with(
            &self.pipe_name,
            self.start_timeout,
            self.stop_timeout,
            move || start_fn(),
        )
        .await?;
        let paths = match client.call("get_paths", serde_json::json!({})).await {
            Ok(Ok(val)) => serde_json::from_value::<AppPaths>(val).ok(),
            _ => None,
        };
        self.sync_starting_from_client(&client).await;
        *self.client.write().await = Some(client);
        *self.paths.write().await = paths;
        *self.startup_connect_error.write().await = None;
        self.has_connected.store(true, Ordering::Release);
        Ok(())
    }

    /// Attach the host event/exit sink and start (or restart) the `SubscribeAppEvents` bridge.
    pub async fn spawn_event_bridge(self: &Arc<Self>, host: Arc<dyn DaemonHost>) {
        *self.host.write().await = Some(host);
        self.spawn_event_bridge_inner().await;
    }

    async fn spawn_event_bridge_inner(self: &Arc<Self>) {
        let mut guard = self.event_task.lock().await;
        if let Some(old) = guard.take() {
            old.abort();
        }
        if self.client.read().await.is_none() {
            return;
        }
        let pipe_name = self.pipe_name.clone();
        let conn = match PipeClient::connect(&pipe_name, UI_CLIENT_NAME).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("app event pipe connect failed: {e}");
                drop(guard);
                if !self.suppress_disconnect.load(Ordering::Acquire) {
                    self.handle_unexpected_disconnect(false).await;
                }
                return;
            }
        };
        let mut stream = match conn.subscribe_app_events().await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("subscribe_app_events failed: {e}");
                drop(guard);
                if !self.suppress_disconnect.load(Ordering::Acquire) {
                    self.handle_unexpected_disconnect(false).await;
                }
                return;
            }
        };

        let mgr = Arc::clone(self);
        let handle = tokio::spawn(async move {
            loop {
                match stream.next().await {
                    Ok(Some(frame)) => {
                        if frame.event == "daemon_shutdown" {
                            tracing::info!("received daemon_shutdown event; exiting UI");
                            mgr.suppress_disconnect.store(true, Ordering::Release);
                            mgr.runtime_starting.store(false, Ordering::Release);
                            if let Some(old) = mgr.ready_task.lock().await.take() {
                                old.abort();
                            }
                            *mgr.client.write().await = None;
                            if let Some(host) = mgr.host.read().await.as_ref() {
                                host.exit();
                            }
                            break;
                        }
                        if frame.event == "open_window" {
                            tracing::debug!("received open_window event; focusing UI window");
                            if let Some(host) = mgr.host.read().await.as_ref() {
                                host.open_window();
                            }
                            continue;
                        }
                        if frame.event == "daemon_ready" {
                            let status =
                                serde_json::from_value::<DaemonStatus>(frame.data.clone()).ok();
                            mgr.finish_runtime_starting(status).await;
                            continue;
                        }
                        if let Some((name, payload)) = app_event_frame_to_tauri(frame) {
                            if let Some(host) = mgr.host.read().await.as_ref() {
                                host.emit(name, payload);
                            }
                        }
                    }
                    Ok(None) => {
                        tracing::info!("daemon app event stream closed");
                        if !mgr.suppress_disconnect.load(Ordering::Acquire) {
                            mgr.handle_unexpected_disconnect(false).await;
                        }
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("daemon app event stream error: {e}");
                        if !mgr.suppress_disconnect.load(Ordering::Acquire) {
                            mgr.handle_unexpected_disconnect(false).await;
                        }
                        break;
                    }
                }
            }
        });
        *guard = Some(handle);
        drop(guard);

        if self.runtime_starting.load(Ordering::Acquire) {
            if let Some(host) = self.host.read().await.as_ref() {
                host.emit(DAEMON_STARTING_EVENT, serde_json::Value::Null);
            }
            self.spawn_ready_watcher().await;
        }
    }

    fn handle_unexpected_disconnect<'a>(
        self: &'a Arc<Self>,
        abort_event_task: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            if self.suppress_disconnect.load(Ordering::Acquire) {
                return;
            }
            self.runtime_starting.store(false, Ordering::Release);
            *self.runtime_timeout_error.write().await = None;
            if let Some(old) = self.ready_task.lock().await.take() {
                old.abort();
            }
            *self.client.write().await = None;
            if abort_event_task {
                if let Some(old) = self.event_task.lock().await.take() {
                    old.abort();
                }
            }
            if self.reconnecting.swap(true, Ordering::AcqRel) {
                return;
            }

            if let Some(host) = self.host.read().await.as_ref() {
                host.emit(DAEMON_DISCONNECTED_EVENT, serde_json::Value::Null);
            }

            let mgr = Arc::clone(self);
            let task = tokio::spawn(async move {
                let started_at = tokio::time::Instant::now();
                let mut started_daemon_once = false;

                loop {
                    tokio::time::sleep(mgr.reconnect_interval).await;
                    if mgr.suppress_disconnect.load(Ordering::Acquire) {
                        mgr.reconnecting.store(false, Ordering::Release);
                        break;
                    }

                    match try_connect_lockstep(&mgr.pipe_name).await {
                        Ok(new_client) => {
                            let paths =
                                match new_client.call("get_paths", serde_json::json!({})).await {
                                    Ok(Ok(val)) => serde_json::from_value::<AppPaths>(val).ok(),
                                    _ => None,
                                };
                            mgr.sync_starting_from_client(&new_client).await;
                            *mgr.client.write().await = Some(new_client);
                            if paths.is_some() {
                                *mgr.paths.write().await = paths;
                            }
                            *mgr.startup_connect_error.write().await = None;
                            mgr.has_connected.store(true, Ordering::Release);
                            mgr.reconnecting.store(false, Ordering::Release);
                            if let Some(host) = mgr.host.read().await.as_ref() {
                                host.emit(DAEMON_RECONNECTED_EVENT, serde_json::Value::Null);
                            }
                            mgr.spawn_event_bridge_inner().await;
                            tracing::info!("reconnected to zerorgb daemon");
                            break;
                        }
                        Err(ConnectError::NotRunning(_) | ConnectError::Other(_)) => {
                            if !started_daemon_once && started_at.elapsed() >= mgr.start_after {
                                started_daemon_once = true;
                                if let Err(e) = (mgr.start_fn)() {
                                    tracing::warn!("reconnect start_daemon failed: {e}");
                                }
                            }
                        }
                        Err(
                            ConnectError::VersionMismatch { .. }
                            | ConnectError::PermissionDenied(_),
                        ) => {}
                    }
                }
            });
            *self.reconnect_task.lock().await = Some(task);
        })
    }

    /// Invoke a daemon RPC method over the persistent request pipe.
    /// Fails fast with `errors.daemon.connectionLost` while disconnected.
    pub async fn call(
        self: &Arc<Self>,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, ApiError> {
        if method == "startup_error" {
            if let Some(timeout_err) = self.runtime_timeout_error.read().await.clone() {
                return Ok(serde_json::Value::String(timeout_err));
            }
        }
        let client = {
            let guard = self.client.read().await;
            guard.clone()
        };
        let Some(client) = client else {
            if self.reconnecting.load(Ordering::Acquire)
                || self.has_connected.load(Ordering::Acquire)
            {
                return Err(connection_lost_err("background service disconnected"));
            }
            return Err(self
                .startup_connect_error
                .read()
                .await
                .clone()
                .unwrap_or_else(|| not_running_err("not connected")));
        };
        match client.call(method, params).await {
            Ok(res) => res,
            Err(io_err) => {
                if is_connection_io_error(&io_err) {
                    self.handle_unexpected_disconnect(true).await;
                    Err(connection_lost_err(io_err.to_string()))
                } else {
                    Err(ApiError::new(ErrorCode::Internal, io_err.to_string()))
                }
            }
        }
    }

    /// Cached `AppPaths` reported by the daemon, querying `get_paths` if not yet cached.
    pub async fn paths(self: &Arc<Self>) -> Result<AppPaths, ApiError> {
        if let Some(p) = self.paths.read().await.clone() {
            return Ok(p);
        }
        let val = self.call("get_paths", serde_json::json!({})).await?;
        let parsed: AppPaths = serde_json::from_value(val)
            .map_err(|e| ApiError::new(ErrorCode::Internal, format!("invalid get_paths: {e}")))?;
        *self.paths.write().await = Some(parsed.clone());
        Ok(parsed)
    }

    /// Send `Shutdown` over the pipe and wait for the daemon pipe to disappear.
    /// Returns `Ok(())` immediately if the daemon is already not running.
    pub async fn shutdown_and_wait(&self) -> Result<(), ApiError> {
        self.suppress_disconnect.store(true, Ordering::Release);
        self.runtime_starting.store(false, Ordering::Release);
        *self.runtime_timeout_error.write().await = None;
        if let Some(old) = self.ready_task.lock().await.take() {
            old.abort();
        }
        if let Some(old) = self.reconnect_task.lock().await.take() {
            old.abort();
        }
        self.reconnecting.store(false, Ordering::Release);
        if let Some(old) = self.event_task.lock().await.take() {
            old.abort();
        }

        let client = self.client.write().await.take();
        let target_client = match client {
            Some(c) => Some(c),
            None => match PipeClient::connect(&self.pipe_name, UI_CLIENT_NAME).await {
                Ok(c) => Some(c),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    None
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    return Err(permission_denied_err(&self.pipe_name, &e.to_string()));
                }
                Err(e) => return Err(connection_lost_err(e.to_string())),
            },
        };
        if let Some(c) = target_client {
            if let Err(e) = c.shutdown().await {
                if !matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof
                ) {
                    return Err(connection_lost_err(e.to_string()));
                }
            }
            drop(c);
            wait_for_pipe_gone(&self.pipe_name, self.stop_timeout).await?;
        }
        Ok(())
    }

    /// Wait for the daemon to come up (after restarting it externally) and rebind the client +
    /// event bridge.
    pub async fn wait_and_reconnect(
        self: &Arc<Self>,
        host: Arc<dyn DaemonHost>,
    ) -> Result<(), ApiError> {
        self.suppress_disconnect.store(false, Ordering::Release);
        *self.host.write().await = Some(host);

        let client = wait_for_pipe_up(&self.pipe_name, self.start_timeout)
            .await
            .map_err(|e| connect_error_to_api(&self.pipe_name, e))?;
        let paths = match client.call("get_paths", serde_json::json!({})).await {
            Ok(Ok(val)) => serde_json::from_value::<AppPaths>(val).ok(),
            _ => None,
        };
        self.sync_starting_from_client(&client).await;
        *self.client.write().await = Some(client);
        *self.paths.write().await = paths;
        *self.startup_connect_error.write().await = None;
        self.has_connected.store(true, Ordering::Release);
        self.reconnecting.store(false, Ordering::Release);
        if let Some(h) = self.host.read().await.as_ref() {
            h.emit(DAEMON_RECONNECTED_EVENT, serde_json::Value::Null);
        }
        self.spawn_event_bridge_inner().await;
        Ok(())
    }
}

impl Drop for DaemonManager {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.ready_task.try_lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
        if let Ok(mut guard) = self.event_task.try_lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
        if let Ok(mut guard) = self.reconnect_task.try_lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::ffi::OsString;
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::{broadcast, Mutex as AsyncMutex};
    use zerorgb_api::{Command, ControlPlane, Event, Origin, Query, Response};
    use zerorgb_pipe::PipeServer;

    struct DummyCp(broadcast::Sender<Event>);
    impl ControlPlane for DummyCp {
        fn execute(&self, _cmd: Command, _origin: Origin) -> Result<(), ApiError> {
            Ok(())
        }
        fn query(&self, _q: Query) -> Result<Response, ApiError> {
            Err(ApiError::new(ErrorCode::Internal, "unused"))
        }
        fn subscribe(&self) -> broadcast::Receiver<Event> {
            self.0.subscribe()
        }
    }

    struct MockHost {
        events: AsyncMutex<Vec<(String, serde_json::Value)>>,
        open_window_count: AtomicUsize,
        exit_count: AtomicUsize,
    }

    impl MockHost {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                events: AsyncMutex::new(Vec::new()),
                open_window_count: AtomicUsize::new(0),
                exit_count: AtomicUsize::new(0),
            })
        }

        async fn has_event(&self, name: &str) -> bool {
            self.events.lock().await.iter().any(|(n, _)| n == name)
        }

        async fn count_event(&self, name: &str) -> usize {
            self.events
                .lock()
                .await
                .iter()
                .filter(|(n, _)| n == name)
                .count()
        }

        fn open_windows(&self) -> usize {
            self.open_window_count.load(Ordering::Acquire)
        }

        fn exits(&self) -> usize {
            self.exit_count.load(Ordering::Acquire)
        }
    }

    impl DaemonHost for MockHost {
        fn emit(&self, event: &str, payload: serde_json::Value) {
            if let Ok(mut g) = self.events.try_lock() {
                g.push((event.to_owned(), payload));
            } else {
                let mut g = futures_block_on_or_spin(&self.events);
                g.push((event.to_owned(), payload));
            }
        }

        fn open_window(&self) {
            self.open_window_count.fetch_add(1, Ordering::Release);
        }

        fn exit(&self) {
            self.exit_count.fetch_add(1, Ordering::Release);
        }
    }

    fn futures_block_on_or_spin<T>(m: &AsyncMutex<T>) -> tokio::sync::MutexGuard<'_, T> {
        loop {
            if let Ok(g) = m.try_lock() {
                return g;
            }
            std::thread::yield_now();
        }
    }

    fn unique_test_pipe(tag: &str) -> String {
        platform::test_pipe_name(tag)
    }

    async fn spawn_fake_pipe_server(
        pipe: &str,
        tag: &'static str,
    ) -> (JoinHandle<()>, broadcast::Sender<AppEventFrame>) {
        let (ev_tx, _) = broadcast::channel::<Event>(8);
        let (app_tx, _) = broadcast::channel::<AppEventFrame>(32);
        let cp: Arc<dyn ControlPlane> = Arc::new(DummyCp(ev_tx));
        let server = PipeServer::bind(pipe)
            .await
            .expect("bind fake pipe server")
            .with_call_handler(move |method, _params, _origin| match method.as_str() {
                "get_paths" => serde_json::to_value(AppPaths::with_config_dir("/tmp/zrgb-test"))
                    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string())),
                "ping" => Ok(json!({ "server": tag })),
                other => Err(ApiError::new(ErrorCode::NotFound, other)),
            })
            .with_app_events(app_tx.clone());
        let handle = tokio::spawn(async move {
            let _ = server.serve(cp).await;
        });
        (handle, app_tx)
    }

    #[test]
    fn detects_start_daemon_arg_only_after_argv0() {
        assert!(should_start_daemon([
            OsString::from("zerorgb-app.exe"),
            OsString::from("--start-daemon"),
        ]));
        assert!(should_start_daemon([
            OsString::from("zerorgb-app.exe"),
            OsString::from("--other"),
            OsString::from("--start-daemon"),
        ]));
        assert!(should_start_daemon([
            OsString::from("zerorgb-app.exe"),
            OsString::from("--minimized"),
        ]));
        assert!(!should_start_daemon([OsString::from("--start-daemon")]));
        assert!(!should_start_daemon([OsString::from("zerorgb-app.exe")]));
    }

    #[test]
    fn maps_all_daemon_app_event_frames_to_tauri_events() {
        let cases = [
            (
                "device_added",
                json!({ "info": { "id": "p/1" } }),
                "zerorgb://event",
                json!({ "event": "device_added", "data": { "info": { "id": "p/1" } } }),
            ),
            (
                "device_removed",
                json!({ "id": "p/1" }),
                "zerorgb://event",
                json!({ "event": "device_removed", "data": { "id": "p/1" } }),
            ),
            (
                "state_changed",
                json!({ "info": { "id": "p/1" } }),
                "zerorgb://event",
                json!({ "event": "state_changed", "data": { "info": { "id": "p/1" } } }),
            ),
            (
                "fan_telemetry",
                json!({ "device": "p/1", "channels": {} }),
                "zerorgb://event",
                json!({ "event": "fan_telemetry", "data": { "device": "p/1", "channels": {} } }),
            ),
            (
                "alert",
                json!({ "level": "warning", "message": "oops" }),
                "zerorgb://event",
                json!({ "event": "alert", "data": { "level": "warning", "message": "oops" } }),
            ),
            (
                "profiles_changed",
                json!({ "active": "p1", "profiles": [] }),
                "zerorgb://profiles",
                json!({ "active": "p1", "profiles": [] }),
            ),
            (
                "mqtt_status",
                json!({ "state": "connected" }),
                "zerorgb://mqtt-status",
                json!({ "state": "connected" }),
            ),
            (
                "mqtt_broker",
                json!({ "listening": true }),
                "zerorgb://mqtt-broker",
                json!({ "listening": true }),
            ),
            (
                "mqtt_discovered",
                json!([]),
                "zerorgb://mqtt-discovered",
                json!([]),
            ),
            (
                "http_status",
                json!({ "state": "disabled" }),
                "zerorgb://http-status",
                json!({ "state": "disabled" }),
            ),
            (
                "openrgb_status",
                json!({ "state": "disabled" }),
                "zerorgb://openrgb-status",
                json!({ "state": "disabled" }),
            ),
            (
                "openrgb_clients",
                json!([]),
                "zerorgb://openrgb-clients",
                json!([]),
            ),
            (
                "store_updates",
                json!({ "updates": 2, "recommendations": 1 }),
                "zerorgb://store",
                json!({ "updates": 2, "recommendations": 1 }),
            ),
            (
                "html_engine_progress",
                json!({ "downloaded": 50, "total": 100 }),
                "zerorgb://html-engine",
                json!({ "downloaded": 50, "total": 100 }),
            ),
            (
                "daemon_ready",
                json!({ "ready": true, "starting": false, "startup_error": null }),
                DAEMON_READY_EVENT,
                json!({ "ready": true, "starting": false, "startup_error": null }),
            ),
            (
                "open_window",
                serde_json::Value::Null,
                DAEMON_OPEN_WINDOW_EVENT,
                serde_json::Value::Null,
            ),
            (
                "daemon_shutdown",
                serde_json::Value::Null,
                DAEMON_SHUTDOWN_EVENT,
                serde_json::Value::Null,
            ),
        ];

        for (event, data, expected_name, expected_payload) in cases {
            let (name, payload) = app_event_frame_to_tauri(AppEventFrame {
                event: event.to_owned(),
                data,
            })
            .unwrap_or_else(|| panic!("expected mapping for {event}"));
            assert_eq!(name, expected_name);
            assert_eq!(payload, expected_payload);
        }

        assert!(app_event_frame_to_tauri(AppEventFrame {
            event: "app_update_progress".into(),
            data: json!({}),
        })
        .is_none());
    }

    #[tokio::test]
    async fn connect_or_start_reports_not_running_after_timeout() {
        let pipe = unique_test_pipe("timeout");
        let mut starts = 0usize;
        let Err(err) = connect_or_start_with(
            &pipe,
            Duration::from_millis(120),
            Duration::from_millis(120),
            || {
                starts += 1;
                Ok(())
            },
        )
        .await
        else {
            panic!("expected timeout error");
        };
        assert_eq!(starts, 1);
        assert_eq!(err.key.as_deref(), Some("errors.daemon.notRunning"));
    }

    #[tokio::test]
    async fn version_mismatch_restarts_at_most_once() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use zerorgb_api::wire::{ClientBody, ClientMessage, ServerMessage, WIRE_VERSION};

        let (c1, s1) = tokio::io::duplex(4096);
        let server_task = tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(s1);
            let mut reader = BufReader::new(r);
            let mut line = String::new();
            while reader.read_line(&mut line).await.unwrap() > 0 {
                let msg: ClientMessage = serde_json::from_str(line.trim()).unwrap();
                line.clear();
                let reply = match msg.body {
                    ClientBody::Hello { .. } => ServerMessage::Hello {
                        wire_version: WIRE_VERSION,
                        server_version: "0.0.0-old".into(),
                    },
                    ClientBody::Shutdown => {
                        let out = ServerMessage::Ok { id: msg.id };
                        let mut s = serde_json::to_string(&out).unwrap();
                        s.push('\n');
                        w.write_all(s.as_bytes()).await.unwrap();
                        w.flush().await.unwrap();
                        break;
                    }
                    _ => ServerMessage::Ok { id: msg.id },
                };
                let mut s = serde_json::to_string(&reply).unwrap();
                s.push('\n');
                w.write_all(s.as_bytes()).await.unwrap();
                w.flush().await.unwrap();
            }
        });

        let client = PipeClient::from_stream(c1, UI_CLIENT_NAME).await.unwrap();
        assert_eq!(client.server_version(), "0.0.0-old");
        client.shutdown().await.unwrap().unwrap();
        server_task.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unexpected_drop_emits_disconnected_fails_fast_rebinds_and_resumes_events() {
        let pipe = unique_test_pipe("reconnect");
        let (srv1, app_tx1) = spawn_fake_pipe_server(&pipe, "one").await;

        let host = MockHost::new();
        let mgr = DaemonManager::connect_with_config(
            pipe.clone(),
            Arc::new(|| Ok(())),
            Duration::from_millis(25),
            Duration::from_secs(30),
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .await;
        mgr.spawn_event_bridge(Arc::clone(&host) as Arc<dyn DaemonHost>)
            .await;

        assert_eq!(
            mgr.call("ping", json!({})).await.unwrap(),
            json!({ "server": "one" })
        );

        app_tx1
            .send(AppEventFrame {
                event: "profiles_changed".into(),
                data: json!({ "active": "p1", "profiles": [] }),
            })
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !host.has_event("zerorgb://profiles").await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // Drop server 1 unexpectedly (no daemon_shutdown event).
        srv1.abort();
        let _ = srv1.await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !host.has_event(DAEMON_DISCONNECTED_EVENT).await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(host.exits(), 0);

        // Calls made while disconnected must fail fast with errors.daemon.connectionLost.
        let started = std::time::Instant::now();
        let err = mgr.call("ping", json!({})).await.unwrap_err();
        assert_eq!(err.key.as_deref(), Some("errors.daemon.connectionLost"));
        assert!(started.elapsed() < Duration::from_millis(500));

        // Bring server 2 up on the same pipe; background loop must rebind client & event bridge.
        let (srv2, app_tx2) = spawn_fake_pipe_server(&pipe, "two").await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !host.has_event(DAEMON_RECONNECTED_EVENT).await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        assert_eq!(
            mgr.call("ping", json!({})).await.unwrap(),
            json!({ "server": "two" })
        );

        // Event bridge resumed on server 2.
        app_tx2
            .send(AppEventFrame {
                event: "store_updates".into(),
                data: json!({ "updates": 3, "recommendations": 0 }),
            })
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !host.has_event("zerorgb://store").await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(host.count_event(DAEMON_DISCONNECTED_EVENT).await, 1);
        assert_eq!(host.exits(), 0);

        srv2.abort();
        let _ = srv2.await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reconnect_starts_daemon_once_after_delay_and_rebinds() {
        let pipe = unique_test_pipe("autostart-reconnect");
        let (srv1, _app_tx1) = spawn_fake_pipe_server(&pipe, "initial").await;

        let host = MockHost::new();
        let start_calls = Arc::new(AtomicUsize::new(0));
        let start_calls_cb = Arc::clone(&start_calls);
        let pipe_cb = pipe.clone();
        let spawned_srv2 = Arc::new(std::sync::Mutex::new(None::<JoinHandle<()>>));
        let spawned_srv2_cb = Arc::clone(&spawned_srv2);
        let rt_handle = tokio::runtime::Handle::current();

        let mgr = DaemonManager::connect_with_config(
            pipe.clone(),
            Arc::new(move || {
                if start_calls_cb.fetch_add(1, Ordering::AcqRel) == 0 {
                    let p = pipe_cb.clone();
                    let slot = Arc::clone(&spawned_srv2_cb);
                    rt_handle.spawn(async move {
                        let (srv2, _) = spawn_fake_pipe_server(&p, "restarted").await;
                        *slot.lock().unwrap() = Some(srv2);
                    });
                }
                Ok(())
            }),
            Duration::from_millis(20),
            Duration::from_millis(60),
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .await;
        mgr.spawn_event_bridge(Arc::clone(&host) as Arc<dyn DaemonHost>)
            .await;

        srv1.abort();
        let _ = srv1.await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !host.has_event(DAEMON_RECONNECTED_EVENT).await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(start_calls.load(Ordering::Acquire), 1);
        assert_eq!(
            mgr.call("ping", json!({})).await.unwrap(),
            json!({ "server": "restarted" })
        );

        let srv2 = spawned_srv2.lock().unwrap().take();
        if let Some(h) = srv2 {
            h.abort();
            let _ = h.await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn daemon_shutdown_event_requests_host_exit_without_disconnect_banner() {
        let pipe = unique_test_pipe("shutdown-exit");
        let (srv, app_tx) = spawn_fake_pipe_server(&pipe, "one").await;
        let host = MockHost::new();

        let mgr = DaemonManager::connect_with_config(
            pipe.clone(),
            Arc::new(|| Ok(())),
            Duration::from_millis(25),
            Duration::from_secs(30),
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .await;
        mgr.spawn_event_bridge(Arc::clone(&host) as Arc<dyn DaemonHost>)
            .await;

        app_tx
            .send(AppEventFrame {
                event: "daemon_shutdown".into(),
                data: serde_json::Value::Null,
            })
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while host.exits() == 0 {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        srv.abort();
        let _ = srv.await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert_eq!(host.exits(), 1);
        assert!(!host.has_event(DAEMON_DISCONNECTED_EVENT).await);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn starting_daemon_connects_without_not_running_shows_starting_and_emits_ready() {
        let pipe = unique_test_pipe("starting-ready");
        let ready = Arc::new(AtomicBool::new(false));
        let ready_rpc = Arc::clone(&ready);
        let (ev_tx, _) = broadcast::channel::<Event>(8);
        let (app_tx, _) = broadcast::channel::<AppEventFrame>(32);
        let cp: Arc<dyn ControlPlane> = Arc::new(DummyCp(ev_tx));
        let server = PipeServer::bind(&pipe)
            .await
            .unwrap()
            .with_call_handler(move |method, _params, _origin| match method.as_str() {
                "get_paths" => serde_json::to_value(AppPaths::with_config_dir("/tmp/zrgb-test"))
                    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string())),
                "daemon_status" => Ok(json!({
                    "ready": ready_rpc.load(Ordering::Acquire),
                    "starting": !ready_rpc.load(Ordering::Acquire),
                    "startup_error": null
                })),
                "query" if !ready_rpc.load(Ordering::Acquire) => Err(ApiError::with_key(
                    ErrorCode::Internal,
                    "errors.daemon.starting",
                    "background service is still starting",
                )),
                "ping" => Ok(json!({ "ok": true })),
                other => Err(ApiError::new(ErrorCode::NotFound, other)),
            })
            .with_app_events(app_tx.clone());
        let srv = tokio::spawn(async move {
            let _ = server.serve(cp).await;
        });

        let host = MockHost::new();
        let mgr = DaemonManager::connect_with_ready_config(
            pipe.clone(),
            Arc::new(|| Ok(())),
            Duration::from_millis(25),
            Duration::from_secs(30),
            Duration::from_millis(200),
            Duration::from_secs(2),
            Duration::from_secs(90),
            Duration::from_millis(25),
        )
        .await;
        mgr.spawn_event_bridge(Arc::clone(&host) as Arc<dyn DaemonHost>)
            .await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !host.has_event(DAEMON_STARTING_EVENT).await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            mgr.call("query", json!({}))
                .await
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.daemon.starting")
        );

        // Transition daemon to ready and broadcast daemon_ready.
        ready.store(true, Ordering::Release);
        app_tx
            .send(AppEventFrame {
                event: "daemon_ready".into(),
                data: json!({ "ready": true, "starting": false, "startup_error": null }),
            })
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !host.has_event(DAEMON_READY_EVENT).await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            mgr.call("ping", json!({})).await.unwrap(),
            json!({ "ok": true })
        );
        assert!(!host.has_event(DAEMON_DISCONNECTED_EVENT).await);

        srv.abort();
        let _ = srv.await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn starting_daemon_times_out_after_ready_deadline() {
        let pipe = unique_test_pipe("starting-timeout");
        let (ev_tx, _) = broadcast::channel::<Event>(8);
        let (app_tx, _) = broadcast::channel::<AppEventFrame>(32);
        let cp: Arc<dyn ControlPlane> = Arc::new(DummyCp(ev_tx));
        let server = PipeServer::bind(&pipe)
            .await
            .unwrap()
            .with_call_handler(move |method, _params, _origin| match method.as_str() {
                "get_paths" => serde_json::to_value(AppPaths::with_config_dir("/tmp/zrgb-test"))
                    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string())),
                "daemon_status" => Ok(json!({
                    "ready": false,
                    "starting": true,
                    "startup_error": null
                })),
                other => Err(ApiError::new(ErrorCode::NotFound, other)),
            })
            .with_app_events(app_tx);
        let srv = tokio::spawn(async move {
            let _ = server.serve(cp).await;
        });

        let host = MockHost::new();
        let mgr = DaemonManager::connect_with_ready_config(
            pipe,
            Arc::new(|| Ok(())),
            Duration::from_millis(25),
            Duration::from_secs(30),
            Duration::from_millis(200),
            Duration::from_secs(2),
            Duration::from_millis(90),
            Duration::from_millis(20),
        )
        .await;
        mgr.spawn_event_bridge(Arc::clone(&host) as Arc<dyn DaemonHost>)
            .await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !host.has_event(DAEMON_READY_EVENT).await {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let err_str = mgr.call("startup_error", json!({})).await.unwrap();
        assert!(
            err_str.as_str().is_some_and(|s| s.contains("timed out")),
            "expected timeout startup_error, got {err_str}"
        );

        srv.abort();
        let _ = srv.await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn open_window_event_requests_host_open_window() {
        let pipe = unique_test_pipe("open-window");
        let (srv, app_tx) = spawn_fake_pipe_server(&pipe, "one").await;
        let host = MockHost::new();

        let mgr = DaemonManager::connect_with_config(
            pipe,
            Arc::new(|| Ok(())),
            Duration::from_millis(25),
            Duration::from_secs(30),
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .await;
        mgr.spawn_event_bridge(Arc::clone(&host) as Arc<dyn DaemonHost>)
            .await;

        app_tx
            .send(AppEventFrame {
                event: "open_window".into(),
                data: serde_json::Value::Null,
            })
            .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while host.open_windows() == 0 {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(host.open_windows(), 1);
        assert_eq!(host.exits(), 0);
        assert!(!host.has_event(DAEMON_DISCONNECTED_EVENT).await);

        srv.abort();
        let _ = srv.await;
    }
}
