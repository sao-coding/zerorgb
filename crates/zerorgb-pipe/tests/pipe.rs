//! Named-pipe / Unix-socket round trip against a fake control plane and RPC handlers.

use parking_lot::Mutex;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, Notify};
use zerorgb_api::wire::{AppEventFrame, ServerMessage, MAX_FRAME_BYTES};
use zerorgb_api::{
    AlertLevel, ApiError, Command, ControlPlane, ErrorCode, Event, Origin, Query, Response,
    StatusInfo, Target,
};
#[cfg(unix)]
use zerorgb_pipe::PipeOptions;
use zerorgb_pipe::{
    serve, PipeClient, PipeServer, CLIENT_EVENT_BUFFER_CAP, CLI_CLIENT_NAME, UI_CLIENT_NAME,
};

struct FakeCp {
    events: broadcast::Sender<Event>,
    executed: Mutex<Vec<(Command, Origin)>>,
}

impl ControlPlane for FakeCp {
    fn execute(&self, cmd: Command, origin: Origin) -> Result<(), ApiError> {
        if matches!(
            cmd,
            Command::ClearOverrides {
                target: Target::Device { .. }
            }
        ) {
            return Err(ApiError::new(ErrorCode::NotFound, "no such device"));
        }
        self.executed.lock().push((cmd, origin));
        Ok(())
    }
    fn query(&self, q: Query) -> Result<Response, ApiError> {
        match q {
            Query::Status => Ok(Response::Status(StatusInfo {
                version: "test".into(),
                uptime_secs: 7,
                device_count: 0,
                plugin_count: 0,
                plugin_dirs: vec![],
            })),
            _ => Err(ApiError::new(ErrorCode::Unsupported, "nope")),
        }
    }
    fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
}

fn unique_pipe() -> String {
    // Parallel tests can read the same clock value, so add a per-process counter.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("zerorgb-test-{}-{nanos}-{seq}", std::process::id());
    if cfg!(windows) {
        format!(r"\\.\pipe\{name}")
    } else {
        format!("{}/{name}.sock", std::env::temp_dir().display())
    }
}

#[cfg(windows)]
#[allow(clippy::unused_async)] // the Unix version awaits
async fn open_raw(name: &str) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(name)
}

#[cfg(unix)]
async fn open_raw(name: &str) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(name).await
}

/// A crashed server leaves its socket file behind; the next one must take over, and nobody else
/// may connect to it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn stale_socket_is_replaced_and_private() {
    use std::os::unix::fs::PermissionsExt;
    let name = unique_pipe();
    drop(std::os::unix::net::UnixListener::bind(&name).unwrap());
    let err = PipeClient::connect(&name, "test").await.err().unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    let (events, _) = broadcast::channel(16);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let server = tokio::spawn({
        let name = name.clone();
        async move { serve(cp, &name).await }
    });
    connect(&name, "test").await;
    let mode = std::fs::metadata(&name).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    server.abort();
    let _ = server.await;
    assert!(!std::path::Path::new(&name).exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn allow_group_sets_group_rw_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base =
        std::env::temp_dir().join(format!("zerorgb-group-test-{}-{nanos}", std::process::id()));
    let sock_dir = base.join("run");
    let path = sock_dir.join("zerorgb.sock");
    let name = path.to_string_lossy().into_owned();
    let server = PipeServer::bind_with_options(&name, PipeOptions { allow_group: true })
        .await
        .unwrap();
    let dir_mode = std::fs::metadata(&sock_dir).unwrap().permissions().mode() & 0o777;
    let sock_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o750);
    assert_eq!(sock_mode, 0o660);
    drop(server);
    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test(flavor = "multi_thread")]
async fn pipe_server_bind_rejects_duplicate_owner() {
    let name = unique_pipe();
    let first = PipeServer::bind(&name).await.unwrap();
    assert!(PipeServer::bind(&name).await.is_err());
    drop(first);
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn bare_custom_pipe_name_is_normalized_for_server_and_client() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let bare = format!("zerorgb-bare-test-{}-{nanos}", std::process::id());
    let (events, _) = broadcast::channel(4);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let server = PipeServer::bind(&bare).await.unwrap();
    let task = tokio::spawn(async move { server.serve(cp).await });
    let client = connect(&bare, CLI_CLIENT_NAME).await;
    assert!(matches!(
        client.query(Query::Status).await.unwrap().unwrap(),
        Response::Status(_)
    ));
    task.abort();
}

async fn connect(name: &str, client: &str) -> PipeClient {
    for _ in 0..100 {
        if let Ok(c) = PipeClient::connect(name, client).await {
            return c;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("could not connect");
}

#[tokio::test(flavor = "multi_thread")]
async fn round_trip_and_events() {
    let (events, _) = broadcast::channel(16);
    let cp = Arc::new(FakeCp {
        events: events.clone(),
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server = tokio::spawn({
        let cp: Arc<dyn ControlPlane> = cp.clone();
        let name = name.clone();
        async move { serve(cp, &name).await }
    });

    let client = connect(&name, CLI_CLIENT_NAME).await;
    assert_ne!(client.server_version(), "");

    // A second server on the same name must fail (single instance).
    let dup = serve(cp.clone(), &name).await;
    assert!(dup.is_err());

    match client.query(Query::Status).await.unwrap() {
        Ok(Response::Status(s)) => assert_eq!(s.uptime_secs, 7),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        client
            .query(Query::Plugins)
            .await
            .unwrap()
            .unwrap_err()
            .code,
        ErrorCode::Unsupported
    );
    client.execute(Command::Rescan).await.unwrap().unwrap();
    assert_eq!(cp.executed.lock()[0], (Command::Rescan, Origin::Cli));
    let err = client
        .execute(Command::ClearOverrides {
            target: Target::Device {
                device: zerorgb_core::DeviceId("x/y".into()),
            },
        })
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    // Two clients at once, second one streams events.
    let mut watcher = connect(&name, "test-watcher").await;
    watcher.subscribe().await.unwrap();
    let ev = Event::alert(AlertLevel::Info, "hi");
    events.send(ev.clone()).unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), watcher.next_event())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, Some(ev));

    // The first client still works while the other streams; origin is Api for non-CLI clients.
    let other = connect(&name, "script").await;
    other
        .execute(Command::ReloadPlugins)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cp.executed.lock()[1], (Command::ReloadPlugins, Origin::Api));
    client.execute(Command::Rescan).await.unwrap().unwrap();

    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_lines_keep_connection() {
    let (events, _) = broadcast::channel(16);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server = tokio::spawn({
        let name = name.clone();
        async move { serve(cp, &name).await }
    });
    let pipe = loop {
        match open_raw(&name).await {
            Ok(p) => break p,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let (r, mut w) = tokio::io::split(pipe);
    let mut lines = BufReader::new(r).lines();

    w.write_all(b"this is not json\n{\"id\":42,\"body\":{\"type\":\"bogus\"}}\n")
        .await
        .unwrap();
    let first: ServerMessage =
        serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert!(
        matches!(first, ServerMessage::Error { id: 0, ref error } if error.code == ErrorCode::InvalidArgument)
    );
    let second: ServerMessage =
        serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(second, ServerMessage::Error { id: 42, .. }));

    w.write_all(b"{\"id\":5,\"body\":{\"type\":\"query\",\"payload\":{\"query\":\"status\"}}}\n")
        .await
        .unwrap();
    let third: ServerMessage =
        serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(third, ServerMessage::Response { id: 5, .. }));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn call_round_trip_api_error_and_ui_origin() {
    let (events, _) = broadcast::channel(8);
    let cp = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server =
        PipeServer::bind(&name)
            .await
            .unwrap()
            .with_call_handler(|method, params, origin| match method.as_str() {
                "echo" => Ok(json!({
                    "method": method,
                    "params": params,
                    "origin": origin,
                })),
                "fail_with_key" => Err(ApiError::with_key(
                    ErrorCode::NotFound,
                    "errors.profile.notFound",
                    "profile not found",
                )
                .with_param("id", "night")
                .with_param("scope", "user")),
                _ => Err(ApiError::new(ErrorCode::NotFound, "unknown method")),
            });
    let cp_dyn: Arc<dyn ControlPlane> = cp.clone();
    let server_task = tokio::spawn(async move { server.serve(cp_dyn).await });

    let ui = connect(&name, UI_CLIENT_NAME).await;
    let res = ui
        .call("echo", json!({ "a": 1, "b": "hi" }))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        res,
        json!({
            "method": "echo",
            "params": { "a": 1, "b": "hi" },
            "origin": "ui",
        })
    );

    // ControlPlane::execute also sees Origin::Ui for UI_CLIENT_NAME.
    ui.execute(Command::Rescan).await.unwrap().unwrap();
    assert_eq!(cp.executed.lock()[0], (Command::Rescan, Origin::Ui));

    // ApiError key and params survive the wire intact.
    let err = ui
        .call("fail_with_key", json!({}))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(err.message, "profile not found");
    assert_eq!(err.key.as_deref(), Some("errors.profile.notFound"));
    assert_eq!(
        err.params
            .as_ref()
            .and_then(|p| p.get("id"))
            .map(String::as_str),
        Some("night")
    );
    assert_eq!(
        err.params
            .as_ref()
            .and_then(|p| p.get("scope"))
            .map(String::as_str),
        Some("user")
    );

    // Non-UI/non-CLI clients still map to Origin::Api.
    let other = connect(&name, "custom-tool").await;
    let res = other.call("echo", json!(null)).await.unwrap().unwrap();
    assert_eq!(res["origin"], json!("api"));

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn async_call_handler_round_trip() {
    let (events, _) = broadcast::channel(4);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server = PipeServer::bind(&name)
        .await
        .unwrap()
        .with_async_call_handler(|method, params, origin| async move {
            tokio::task::yield_now().await;
            Ok(json!({ "method": method, "params": params, "origin": origin }))
        });
    let server_task = tokio::spawn(async move { server.serve(cp).await });

    let client = connect(&name, UI_CLIENT_NAME).await;
    let res = client
        .call("ping", json!({ "n": 1 }))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        res,
        json!({ "method": "ping", "params": { "n": 1 }, "origin": "ui" })
    );

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_call_does_not_block_fast_query_on_same_connection() {
    let (events, _) = broadcast::channel(8);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();

    let slow_started = Arc::new(Notify::new());
    let release_slow = Arc::new(std::sync::Mutex::new(None::<std::sync::mpsc::Sender<()>>));
    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    *release_slow.lock().unwrap() = Some(gate_tx);
    let gate_rx = Arc::new(std::sync::Mutex::new(Some(gate_rx)));

    let server = PipeServer::bind(&name).await.unwrap().with_call_handler({
        let slow_started = Arc::clone(&slow_started);
        let gate_rx = Arc::clone(&gate_rx);
        move |method, _params, _origin| {
            if method == "slow" {
                slow_started.notify_one();
                let rx = gate_rx.lock().unwrap().take().unwrap();
                let _ = rx.recv();
                Ok(json!({ "done": "slow" }))
            } else {
                Ok(json!({ "done": method }))
            }
        }
    });
    let server_task = tokio::spawn(async move { server.serve(cp).await });

    // Single connection shared by multiple concurrent tasks (Clone, no &mut self).
    let client = connect(&name, UI_CLIENT_NAME).await;
    let slow_client = client.clone();
    let slow_task = tokio::spawn(async move { slow_client.call("slow", json!({})).await });

    // Wait until the server handler is actively blocked inside the slow call.
    tokio::time::timeout(Duration::from_secs(2), slow_started.notified())
        .await
        .expect("slow call did not start in time");

    // Fast Query and fast Call on the exact same connection must complete before `slow` is released.
    let fast_query = client.clone();
    let fast_call = client.clone();
    let (q_res, c_res) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            fast_query.query(Query::Status),
            fast_call.call("fast", json!({})),
        )
    })
    .await
    .expect("fast query/call were head-of-line blocked by slow call");

    assert!(matches!(q_res.unwrap().unwrap(), Response::Status(_)));
    assert_eq!(c_res.unwrap().unwrap(), json!({ "done": "fast" }));

    // Now unblock the slow call and verify it completes cleanly too.
    release_slow
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .send(())
        .unwrap();
    let slow_res = tokio::time::timeout(Duration::from_secs(2), slow_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(slow_res, json!({ "done": "slow" }));

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribe_app_events_delivers_frames_and_errors_when_disabled() {
    let (events, _) = broadcast::channel(8);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });

    // Server without app events rejects SubscribeAppEvents clearly.
    let disabled_name = unique_pipe();
    let disabled_server = PipeServer::bind(&disabled_name).await.unwrap();
    let disabled_task = tokio::spawn({
        let cp = Arc::clone(&cp);
        async move { disabled_server.serve(cp).await }
    });
    let client = connect(&disabled_name, UI_CLIENT_NAME).await;
    let err = client.subscribe_app_events().await.err().unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
    disabled_task.abort();

    // Server with app events delivers opaque { event, data } frames in order.
    let name = unique_pipe();
    let (app_tx, _) = broadcast::channel(16);
    let server = PipeServer::bind(&name)
        .await
        .unwrap()
        .with_app_events(app_tx.clone());
    let server_task = tokio::spawn(async move { server.serve(cp).await });

    let client = connect(&name, UI_CLIENT_NAME).await;
    let mut stream = client.subscribe_app_events().await.unwrap();

    let first = AppEventFrame {
        event: "profiles_changed".into(),
        data: json!({ "active": "p1", "profiles": [{ "id": "p1", "name": "Night" }] }),
    };
    let second = AppEventFrame {
        event: "http_status".into(),
        data: json!({ "state": "listening", "addr": "127.0.0.1:6743" }),
    };
    app_tx.send(first.clone()).unwrap();
    app_tx.send(second.clone()).unwrap();

    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .unwrap()
            .unwrap(),
        Some(first)
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .unwrap()
            .unwrap(),
        Some(second)
    );

    drop(app_tx);
    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_acks_and_fires_hook_and_channel() {
    let (events, _) = broadcast::channel(4);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let hook_fired = Arc::new(AtomicBool::new(false));
    let server = PipeServer::bind(&name).await.unwrap().with_shutdown_hook({
        let hook_fired = Arc::clone(&hook_fired);
        move || {
            hook_fired.store(true, Ordering::SeqCst);
        }
    });
    let mut shutdown_rx = server.shutdown_rx();
    assert!(!*shutdown_rx.borrow());

    let server_task = tokio::spawn(async move { server.serve(cp).await });

    let client = connect(&name, UI_CLIENT_NAME).await;
    client.shutdown().await.unwrap().unwrap();

    tokio::time::timeout(Duration::from_secs(2), shutdown_rx.wait_for(|&v| v))
        .await
        .expect("shutdown_rx did not become true")
        .unwrap();
    assert!(hook_fired.load(Ordering::SeqCst));

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn v1_hello_is_rejected_with_clear_error_and_closes() {
    let (events, _) = broadcast::channel(4);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server_task = tokio::spawn({
        let name = name.clone();
        async move { serve(cp, &name).await }
    });

    let pipe = loop {
        match open_raw(&name).await {
            Ok(p) => break p,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let (r, mut w) = tokio::io::split(pipe);
    let mut lines = BufReader::new(r).lines();

    w.write_all(
        b"{\"id\":1,\"body\":{\"type\":\"hello\",\"payload\":{\"wire_version\":1,\"client\":\"zerorgb-app\"}}}\n",
    )
    .await
    .unwrap();
    w.flush().await.unwrap();

    let reply_line = lines.next_line().await.unwrap().unwrap();
    let reply: ServerMessage = serde_json::from_str(&reply_line).unwrap();
    match reply {
        ServerMessage::Error { id: 1, error } => {
            assert_eq!(error.code, ErrorCode::Unsupported);
            assert!(
                error.message.contains("wire version 1") && error.message.contains('2'),
                "unexpected error message: {}",
                error.message
            );
        }
        other => panic!("expected Error, got {other:?}"),
    }

    // Server closes the connection after rejecting v1 Hello.
    assert_eq!(lines.next_line().await.unwrap(), None);
    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn oversize_frame_returns_error_and_closes_without_oom() {
    let (events, _) = broadcast::channel(4);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server_task = tokio::spawn({
        let name = name.clone();
        async move { serve(cp, &name).await }
    });

    let pipe = loop {
        match open_raw(&name).await {
            Ok(p) => break p,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let (r, mut w) = tokio::io::split(pipe);
    let mut lines = BufReader::new(r).lines();

    // Stream > 64 MiB without a newline in 1 MiB chunks; server must reject before buffering more.
    let writer = tokio::spawn(async move {
        let chunk = vec![b'a'; 1024 * 1024];
        let chunks = (MAX_FRAME_BYTES / chunk.len()) + 2;
        for _ in 0..chunks {
            if w.write_all(&chunk).await.is_err() {
                break;
            }
        }
    });

    let reply_line = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .expect("timed out waiting for oversize error")
        .unwrap()
        .expect("expected error reply before EOF");
    let reply: ServerMessage = serde_json::from_str(&reply_line).unwrap();
    match reply {
        ServerMessage::Error { id: 0, error } => {
            assert_eq!(error.code, ErrorCode::InvalidArgument);
            assert!(
                error.message.contains("exceeds maximum size"),
                "unexpected error: {}",
                error.message
            );
        }
        other => panic!("expected Error, got {other:?}"),
    }

    // Connection closes cleanly after the error reply.
    assert!(matches!(lines.next_line().await, Ok(None) | Err(_)));
    let _ = writer.await;

    // Server remains healthy for subsequent clients.
    let client = connect(&name, CLI_CLIENT_NAME).await;
    assert!(matches!(
        client.query(Query::Status).await.unwrap().unwrap(),
        Response::Status(_)
    ));

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn request_on_subscribed_client_clone_fails_immediately() {
    let (events, _) = broadcast::channel(8);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let (app_tx, _) = broadcast::channel(8);

    let slow_started = Arc::new(Notify::new());
    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    let gate_rx = Arc::new(std::sync::Mutex::new(Some(gate_rx)));

    let server = PipeServer::bind(&name)
        .await
        .unwrap()
        .with_app_events(app_tx)
        .with_call_handler({
            let slow_started = Arc::clone(&slow_started);
            let gate_rx = Arc::clone(&gate_rx);
            move |method, _params, _origin| {
                if method == "slow" {
                    slow_started.notify_one();
                    if let Some(rx) = gate_rx.lock().unwrap().take() {
                        let _ = rx.recv();
                    }
                }
                Ok(json!({ "ok": true }))
            }
        });
    let server_task = tokio::spawn(async move { server.serve(cp).await });

    // 1. Subscribing first makes subsequent calls on a clone fail immediately instead of hanging.
    let client = connect(&name, UI_CLIENT_NAME).await;
    let clone = client.clone();
    let _stream = client.subscribe_app_events().await.unwrap();

    let err = tokio::time::timeout(
        Duration::from_millis(500),
        clone.call("get_http_api", json!({})),
    )
    .await
    .expect("call() on subscribed clone hung")
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);

    let q_err = tokio::time::timeout(Duration::from_millis(500), clone.query(Query::Status))
        .await
        .expect("query() on subscribed clone hung")
        .unwrap_err();
    assert_eq!(q_err.kind(), std::io::ErrorKind::InvalidInput);

    // 2. Any call already pending when another clone subscribes also fails immediately.
    let client2 = connect(&name, UI_CLIENT_NAME).await;
    let clone2 = client2.clone();
    let pending_task = tokio::spawn(async move { clone2.call("slow", json!({})).await });

    tokio::time::timeout(Duration::from_secs(2), slow_started.notified())
        .await
        .expect("slow call did not start");

    let _stream2 = client2.subscribe_app_events().await.unwrap();
    let pending_err = tokio::time::timeout(Duration::from_millis(500), pending_task)
        .await
        .expect("already-pending call hung after subscribe")
        .unwrap()
        .unwrap_err();
    assert_eq!(pending_err.kind(), std::io::ErrorKind::InvalidInput);

    let _ = gate_tx.send(());
    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn non_consuming_subscriber_keeps_client_buffer_bounded() {
    let (events, _) = broadcast::channel(4096);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events: events.clone(),
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let (app_tx, _) = broadcast::channel(4096);
    let server = PipeServer::bind(&name)
        .await
        .unwrap()
        .with_app_events(app_tx.clone());
    let server_task = tokio::spawn(async move { server.serve(cp).await });

    let total = CLIENT_EVENT_BUFFER_CAP + 500;

    // AppEventStream buffer cap.
    let client = connect(&name, UI_CLIENT_NAME).await;
    let mut app_stream = client.subscribe_app_events().await.unwrap();
    for i in 0..total {
        app_tx
            .send(AppEventFrame {
                event: "tick".into(),
                data: json!({ "i": i }),
            })
            .unwrap();
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while app_stream.dropped() < 500 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected >= 500 dropped app events, got {}",
            app_stream.dropped()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    for i in 0..CLIENT_EVENT_BUFFER_CAP {
        let frame = tokio::time::timeout(Duration::from_secs(2), app_stream.next())
            .await
            .unwrap()
            .unwrap()
            .expect("expected buffered frame");
        assert_eq!(frame.data["i"], json!(i));
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(50), app_stream.next())
            .await
            .is_err(),
        "expected no more than CLIENT_EVENT_BUFFER_CAP buffered frames"
    );
    assert_eq!(app_stream.dropped(), 500);
    drop(app_tx);

    // Runtime Event buffer cap.
    let mut ev_client = connect(&name, CLI_CLIENT_NAME).await;
    ev_client.subscribe().await.unwrap();
    for i in 0..total {
        events
            .send(Event::alert(AlertLevel::Info, format!("ev-{i}")))
            .unwrap();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while ev_client.dropped_events() < 500 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected >= 500 dropped runtime events, got {}",
            ev_client.dropped_events()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(ev_client.dropped_events(), 500);

    server_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn tracks_active_ui_app_event_subscribers_across_connect_and_drop() {
    let (events, _) = broadcast::channel(8);
    let (app_tx, _) = broadcast::channel::<AppEventFrame>(8);
    let cp: Arc<dyn ControlPlane> = Arc::new(FakeCp {
        events,
        executed: Mutex::new(vec![]),
    });
    let name = unique_pipe();
    let server = PipeServer::bind(&name)
        .await
        .unwrap()
        .with_app_events(app_tx);
    let ui_subs = server.ui_subscriber_count();
    assert_eq!(ui_subs.load(std::sync::atomic::Ordering::Acquire), 0);

    let server_task = tokio::spawn(async move { server.serve(cp).await });

    // CLI subscriber does not count as a UI subscriber.
    let cli = connect(&name, CLI_CLIENT_NAME).await;
    let cli_stream = cli.subscribe_app_events().await.unwrap();
    assert_eq!(ui_subs.load(std::sync::atomic::Ordering::Acquire), 0);

    // UI request connection alone (not subscribed) also stays 0.
    let ui_req = connect(&name, UI_CLIENT_NAME).await;
    assert_eq!(ui_subs.load(std::sync::atomic::Ordering::Acquire), 0);

    // UI SubscribeAppEvents increments immediately and decrements immediately on drop.
    let ui_ev = connect(&name, UI_CLIENT_NAME).await;
    let ui_stream = ui_ev.subscribe_app_events().await.unwrap();
    assert_eq!(ui_subs.load(std::sync::atomic::Ordering::Acquire), 1);

    drop(ui_stream);
    drop(ui_ev);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while ui_subs.load(std::sync::atomic::Ordering::Acquire) > 0 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    drop(cli_stream);
    drop(cli);
    drop(ui_req);
    server_task.abort();
}
