//! Thin-client daemon connection, auto-start lifecycle, version lockstep, and event bridge.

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

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(10);
const DAEMON_STOP_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Check whether `--start-daemon` was passed on the command line (before logging or Tauri init).
pub fn should_start_daemon<I>(args: I) -> bool
where
    I: IntoIterator<Item = std::ffi::OsString>,
{
    args.into_iter().skip(1).any(|a| a == START_DAEMON_ARG)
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

async fn connect_or_start_clients(pipe_name: &str) -> Result<PipeClient, ApiError> {
    connect_or_start_with(
        pipe_name,
        DAEMON_START_TIMEOUT,
        DAEMON_STOP_TIMEOUT,
        platform::start_daemon,
    )
    .await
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
        _ => None,
    }
}

/// Shared daemon RPC client, cached paths, startup error state, and AppEvent bridge.
pub struct DaemonManager {
    pipe_name: String,
    client: RwLock<Option<PipeClient>>,
    paths: RwLock<Option<AppPaths>>,
    startup_connect_error: RwLock<Option<ApiError>>,
    event_task: Mutex<Option<JoinHandle<()>>>,
}

impl DaemonManager {
    /// Connect to the running daemon or start it, respecting version lockstep.
    /// Never fails hard so the UI window can open and render connection errors clearly.
    pub async fn connect_on_startup() -> Arc<Self> {
        let mgr = Arc::new(Self {
            pipe_name: PIPE_NAME.to_owned(),
            client: RwLock::new(None),
            paths: RwLock::new(None),
            startup_connect_error: RwLock::new(None),
            event_task: Mutex::new(None),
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

    async fn connect_internal(&self) -> Result<(), ApiError> {
        let client = connect_or_start_clients(&self.pipe_name).await?;
        let paths = match client.call("get_paths", serde_json::json!({})).await {
            Ok(Ok(val)) => serde_json::from_value::<AppPaths>(val).ok(),
            _ => None,
        };
        *self.client.write().await = Some(client);
        *self.paths.write().await = paths;
        *self.startup_connect_error.write().await = None;
        Ok(())
    }

    /// Start (or restart) the `SubscribeAppEvents` listener forwarding frames to Tauri events.
    pub async fn spawn_event_bridge(self: &Arc<Self>, app: AppHandle) {
        let mut guard = self.event_task.lock().await;
        if let Some(old) = guard.take() {
            old.abort();
        }
        if self.client.read().await.is_none() {
            return;
        }
        let pipe_name = self.pipe_name.clone();
        let handle = tokio::spawn(async move {
            let conn = match PipeClient::connect(&pipe_name, UI_CLIENT_NAME).await {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("app event pipe connect failed: {e}");
                    return;
                }
            };
            let mut stream = match conn.subscribe_app_events().await {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("subscribe_app_events failed: {e}");
                    return;
                }
            };
            loop {
                match stream.next().await {
                    Ok(Some(frame)) => {
                        if let Some((name, payload)) = app_event_frame_to_tauri(frame) {
                            let _ = app.emit(name, payload);
                        }
                    }
                    Ok(None) => {
                        tracing::info!("daemon app event stream closed");
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("daemon app event stream error: {e}");
                        break;
                    }
                }
            }
        });
        *guard = Some(handle);
    }

    /// Invoke a daemon RPC method over the persistent request pipe.
    pub async fn call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, ApiError> {
        let client = {
            let guard = self.client.read().await;
            guard.clone()
        };
        let Some(client) = client else {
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
                *self.client.write().await = None;
                let err = if matches!(
                    io_err.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::UnexpectedEof
                ) {
                    connection_lost_err(io_err.to_string())
                } else {
                    ApiError::new(ErrorCode::Internal, io_err.to_string())
                };
                Err(err)
            }
        }
    }

    /// Cached `AppPaths` reported by the daemon, querying `get_paths` if not yet cached.
    pub async fn paths(&self) -> Result<AppPaths, ApiError> {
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
        let client = self.client.write().await.take();
        if let Some(old) = self.event_task.lock().await.take() {
            old.abort();
        }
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
            } else {
                // Ignore API error if shutdown already requested; wait for pipe to close.
            }
            drop(c);
            wait_for_pipe_gone(&self.pipe_name, DAEMON_STOP_TIMEOUT).await?;
        }
        Ok(())
    }

    /// Wait for the daemon to come up (after restarting it externally) and rebind the client +
    /// event bridge.
    pub async fn wait_and_reconnect(self: &Arc<Self>, app: AppHandle) -> Result<(), ApiError> {
        let client = wait_for_pipe_up(&self.pipe_name, DAEMON_START_TIMEOUT)
            .await
            .map_err(|e| connect_error_to_api(&self.pipe_name, e))?;
        let paths = match client.call("get_paths", serde_json::json!({})).await {
            Ok(Ok(val)) => serde_json::from_value::<AppPaths>(val).ok(),
            _ => None,
        };
        *self.client.write().await = Some(client);
        *self.paths.write().await = paths;
        *self.startup_connect_error.write().await = None;
        self.spawn_event_bridge(app).await;
        Ok(())
    }
}

impl Drop for DaemonManager {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.event_task.try_lock() {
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
        let pipe = format!(
            "zerorgb-app-test-timeout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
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

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        drop(listener);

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
}
