//! Windows platform helpers for `zerorgb-cli`.

#[cfg(feature = "daemon")]
use std::path::PathBuf;
#[cfg(feature = "daemon")]
use zerorgb_service::AppPaths;

pub fn permission_denied_hint(pipe: &str) -> String {
    format!(
        "permission denied connecting to {pipe}: zerorgb may be running as Administrator — try running this command from an elevated terminal"
    )
}

#[cfg(feature = "daemon")]
pub fn resolve_daemon_paths(config_dir: Option<PathBuf>) -> AppPaths {
    match config_dir {
        Some(dir) => AppPaths::with_config_dir(dir),
        None => AppPaths::default_for_user(),
    }
}

#[cfg(feature = "daemon")]
pub fn resolve_daemon_pipe(pipe: &str, _pipe_is_default: bool) -> (String, bool) {
    (pipe.to_owned(), false)
}

#[cfg(feature = "daemon")]
pub fn session_lock_watcher() -> std::sync::Arc<dyn zerorgb_service::SessionLockWatcher> {
    std::sync::Arc::new(zerorgb_service::NoopSessionLockWatcher)
}

#[cfg(feature = "daemon")]
pub async fn wait_for_shutdown_signal() {
    if let Err(e) = tokio::signal::ctrl_c().await {
        tracing::warn!("cannot install Ctrl+C handler: {e}");
        std::future::pending::<()>().await;
    } else {
        tracing::info!("received Ctrl+C");
    }
}

#[cfg(all(test, feature = "daemon"))]
pub fn test_pipe_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("zerorgb-daemon-{tag}-{}-{nanos}", std::process::id())
}
