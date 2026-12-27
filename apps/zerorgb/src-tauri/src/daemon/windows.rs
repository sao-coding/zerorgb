//! Windows daemon lifecycle and fast-path `--start-daemon` launcher.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

/// Starts the console-subsystem daemon with no console, so no hidden `conhost.exe` stays alive
/// next to it.
const DETACHED_PROCESS: u32 = 0x0000_0008;

fn daemon_executable() -> Result<PathBuf, String> {
    let current = std::env::current_exe()
        .map_err(|e| format!("cannot resolve current executable path: {e}"))?;
    let dir = current
        .parent()
        .ok_or_else(|| "cannot resolve executable parent directory".to_owned())?;
    Ok(dir.join("zerorgb.exe"))
}

fn spawn_daemon_hidden(exe: &Path) -> Result<(), String> {
    if !exe.is_file() {
        return Err(format!("daemon executable not found at {}", exe.display()));
    }
    let mut cmd = Command::new(exe);
    cmd.arg("daemon")
        .creation_flags(DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to spawn {}: {e}", exe.display()))
}

/// Fast path for `zerorgb-app.exe --start-daemon`: spawn sibling `zerorgb.exe daemon` hidden
/// without creating any console window and exit immediately.
pub fn run_start_daemon() -> i32 {
    if std::env::args_os().any(|a| a == super::LEGACY_AUTOSTART_ARG) {
        crate::system::admin::replace_legacy_task();
    }
    match daemon_executable().and_then(|exe| spawn_daemon_hidden(&exe)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// Start the daemon from the UI: run the registered logon task if present (its ACL grants
/// `GRGX` to the owning user so an unelevated UI can start an elevated task without UAC),
/// otherwise spawn sibling `zerorgb.exe daemon` with `DETACHED_PROCESS`.
pub fn start_daemon() -> Result<(), String> {
    if crate::system::admin::schtasks_exists() {
        match crate::system::admin::schtasks_run() {
            Ok(()) => return Ok(()),
            Err(e) => {
                tracing::warn!(
                    "failed to start daemon via Task Scheduler ({}); falling back to direct spawn",
                    e.message
                );
            }
        }
    }
    let exe = daemon_executable()?;
    spawn_daemon_hidden(&exe)
}

/// Explain why connecting to the daemon pipe failed with `PermissionDenied`.
pub fn permission_denied_detail(pipe: &str, raw: &str) -> String {
    format!(
        "permission denied connecting to {pipe} ({raw}); the daemon may be running under another user or higher integrity level"
    )
}

/// Map a Windows `io::Error` from `PipeClient::connect` if needed (already `PermissionDenied` on
/// `ERROR_ACCESS_DENIED`).
#[allow(dead_code)]
pub fn is_access_denied(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied
        || err.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
}

#[cfg(test)]
pub fn test_pipe_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("zerorgb-app-{tag}-{}-{nanos}", std::process::id())
}
