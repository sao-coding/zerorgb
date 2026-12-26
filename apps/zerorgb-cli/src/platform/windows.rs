//! Windows platform helpers for `zerorgb-cli`.

#[cfg(feature = "daemon")]
use std::path::PathBuf;
#[cfg(feature = "daemon")]
use std::sync::{Arc, OnceLock};
#[cfg(feature = "daemon")]
use tokio::sync::Notify;
#[cfg(feature = "daemon")]
use windows_sys::Win32::System::Console::{
    SetConsoleCtrlHandler, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
};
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

#[cfg(feature = "desktop")]
pub const ELEVATION_SUPPORTED: bool = true;
#[cfg(feature = "desktop")]
pub const PAWNIO_SUPPORTED: bool = true;
#[cfg(feature = "desktop")]
pub const FOREGROUND_HELPER_SUPPORTED: bool = false;

#[cfg(feature = "daemon")]
pub fn notify_ready() {}

#[cfg(all(feature = "daemon", not(feature = "desktop")))]
pub fn session_lock_watcher() -> std::sync::Arc<dyn zerorgb_service::SessionLockWatcher> {
    std::sync::Arc::new(zerorgb_service::NoopSessionLockWatcher)
}

#[cfg(feature = "daemon")]
static CONSOLE_SHUTDOWN: OnceLock<Arc<Notify>> = OnceLock::new();

#[cfg(feature = "daemon")]
unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
    match ctrl_type {
        CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
            tracing::info!("received Windows console control event {ctrl_type}");
            if let Some(notify) = CONSOLE_SHUTDOWN.get() {
                notify.notify_waiters();
            }
            1
        }
        _ => 0,
    }
}

#[cfg(feature = "daemon")]
pub async fn wait_for_shutdown_signal() {
    let notify = CONSOLE_SHUTDOWN.get_or_init(|| Arc::new(Notify::new()));
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
    }
    let notified = notify.notified();
    tokio::pin!(notified);
    tokio::select! {
        res = tokio::signal::ctrl_c() => {
            if let Err(e) = res {
                tracing::warn!("cannot install Ctrl+C handler: {e}");
                notified.await;
            } else {
                tracing::info!("received Ctrl+C");
            }
        }
        () = &mut notified => {}
    }
}

#[cfg(test)]
pub fn test_pipe_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("zerorgb-daemon-{tag}-{}-{nanos}", std::process::id())
}
