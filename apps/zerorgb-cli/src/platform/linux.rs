//! Linux platform helpers for `zerorgb-cli`.

#[cfg(feature = "daemon")]
use std::path::PathBuf;
#[cfg(feature = "daemon")]
use zerorgb_service::AppPaths;

pub fn permission_denied_hint(pipe: &str) -> String {
    format!(
        "permission denied connecting to {pipe}: ensure your user has access to the zerorgb socket (for example, membership in the `zerorgb` group)"
    )
}

#[cfg(feature = "daemon")]
pub fn resolve_daemon_paths(config_dir: Option<PathBuf>) -> AppPaths {
    if let Some(dir) = config_dir {
        return AppPaths::with_config_dir(dir);
    }
    let env_dir = |key: &str| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
    };
    let state_dir = env_dir("STATE_DIRECTORY");
    let cfg_dir = env_dir("CONFIGURATION_DIRECTORY");
    if let Some(root) = state_dir.as_ref().or(cfg_dir.as_ref()) {
        let mut paths = AppPaths::with_config_dir(root.clone());
        if let Some(cfg) = cfg_dir {
            paths.locales_dir = cfg.join("locales");
            paths.secrets_dir = cfg.clone();
            paths.config_dir = cfg;
        }
        if let Some(cache) = env_dir("CACHE_DIRECTORY") {
            paths.cache_dir = cache;
        }
        if let Some(logs) = env_dir("LOGS_DIRECTORY") {
            paths.log_dir = logs;
        }
        return paths;
    }
    AppPaths::default_for_user()
}

#[cfg(feature = "daemon")]
pub fn resolve_daemon_pipe(pipe: &str, pipe_is_default: bool) -> (String, bool) {
    if pipe_is_default {
        if let Some(runtime_dir) = std::env::var_os("RUNTIME_DIRECTORY").filter(|v| !v.is_empty()) {
            let sock = PathBuf::from(runtime_dir).join("zerorgb.sock");
            return (sock.to_string_lossy().into_owned(), true);
        }
    }
    (pipe.to_owned(), false)
}

#[cfg(feature = "desktop")]
pub const ELEVATION_SUPPORTED: bool = false;
#[cfg(feature = "desktop")]
pub const PAWNIO_SUPPORTED: bool = false;
#[cfg(feature = "desktop")]
pub const FOREGROUND_HELPER_SUPPORTED: bool = true;

#[cfg(feature = "daemon")]
fn send_sd_notify(socket: &std::ffi::OsStr, payload: &[u8]) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::net::UnixDatagram;
    use std::path::Path;

    let sock = UnixDatagram::unbound()?;
    let bytes = socket.as_bytes();
    if let Some(abstract_name) = bytes.strip_prefix(b"@") {
        use std::os::linux::net::SocketAddrExt;
        let addr = std::os::unix::net::SocketAddr::from_abstract_name(abstract_name)?;
        sock.send_to_addr(payload, &addr)?;
    } else {
        sock.send_to(payload, Path::new(socket))?;
    }
    Ok(())
}

#[cfg(feature = "daemon")]
pub fn notify_ready() {
    let Some(socket) = std::env::var_os("NOTIFY_SOCKET").filter(|v| !v.is_empty()) else {
        return;
    };
    if let Err(e) = send_sd_notify(&socket, b"READY=1") {
        tracing::warn!("sd_notify READY=1 failed: {e}");
    }
}

#[cfg(all(feature = "daemon", not(feature = "desktop")))]
pub fn session_lock_watcher() -> std::sync::Arc<dyn zerorgb_service::SessionLockWatcher> {
    std::sync::Arc::new(zerorgb_service::SystemSessionLockWatcher::new())
}

#[cfg(feature = "daemon")]
pub async fn wait_for_shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        tracing::warn!("cannot install signal handlers; waiting for Ctrl+C");
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    tokio::select! {
        _ = term.recv() => { tracing::info!("received SIGTERM"); }
        _ = int.recv() => { tracing::info!("received SIGINT"); }
    }
}

#[cfg(all(test, feature = "daemon"))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixDatagram;

    #[test]
    fn sd_notify_sends_ready_datagram() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "zerorgb-notify-test-{}-{nanos}.sock",
            std::process::id()
        ));
        let rx = UnixDatagram::bind(&path).unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();

        send_sd_notify(path.as_os_str(), b"READY=1").unwrap();

        let mut buf = [0u8; 32];
        let n = rx.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"READY=1");
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
pub fn test_pipe_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(
        "{}/zerorgb-daemon-{tag}-{}-{nanos}.sock",
        std::env::temp_dir().display(),
        std::process::id()
    )
}
