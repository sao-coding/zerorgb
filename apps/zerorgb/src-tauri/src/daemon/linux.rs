//! Linux daemon lifecycle and `--start-daemon` launcher.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const USER_UNIT_NAME: &str = "zerorgb.service";
const ENV_IMPORT_VARS: &[&str] = &["WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP"];

/// True if a `zerorgb.service` systemd user unit is installed.
pub fn systemd_user_unit_exists() -> bool {
    let Ok(output) = crate::platform::system_command("systemctl")
        .args(["--user", "list-unit-files", USER_UNIT_NAME, "--no-legend"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.split_whitespace().next() == Some(USER_UNIT_NAME))
}

fn import_session_environment() {
    let present: Vec<&str> = ENV_IMPORT_VARS
        .iter()
        .copied()
        .filter(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
        .collect();
    if present.is_empty() {
        return;
    }
    let mut cmd = crate::platform::system_command("systemctl");
    cmd.args(["--user", "import-environment"])
        .args(&present)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = cmd.status();
}

fn start_via_systemd() -> Result<(), String> {
    import_session_environment();
    let output = crate::platform::system_command("systemctl")
        .args(["--user", "start", USER_UNIT_NAME])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to execute systemctl --user start: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if stderr.is_empty() {
        format!(
            "systemctl --user start {USER_UNIT_NAME} exited with {}",
            output.status
        )
    } else {
        stderr
    })
}

fn resolve_daemon_binary() -> PathBuf {
    if let Some(app_dir) = std::env::var_os("APPDIR").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(app_dir).join("usr/bin/zerorgb");
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(sibling) = exe.parent().map(|d| d.join("zerorgb")) {
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from(OsStr::new("zerorgb"))
}

fn spawn_daemon_direct() -> Result<(), String> {
    let bin = resolve_daemon_binary();
    // Keep APPDIR/APPIMAGE in the environment when spawning from an AppImage so the daemon's
    // tray "Open zerorgb" action can relaunch `$APPIMAGE`.
    let mut cmd = Command::new(&bin);
    cmd.arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to spawn {} daemon: {e}", bin.display()))
}

/// Fast path for `zerorgb-app --start-daemon`: start the daemon via `systemctl --user` if the
/// user unit exists, otherwise spawn `zerorgb daemon` directly.
pub fn run_start_daemon() -> i32 {
    match start_daemon() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// Start the daemon on Linux: `systemctl --user import-environment` + `systemctl --user start`
/// when `zerorgb.service` exists, else direct spawn (including AppImage `$APPDIR/usr/bin/zerorgb`).
pub fn start_daemon() -> Result<(), String> {
    if systemd_user_unit_exists() {
        match start_via_systemd() {
            Ok(()) => return Ok(()),
            Err(e) => {
                tracing::warn!("systemctl --user start failed ({e}); falling back to direct spawn");
            }
        }
    }
    spawn_daemon_direct()
}

/// Explain why connecting to the daemon socket failed with `PermissionDenied`.
pub fn permission_denied_detail(pipe: &str, raw: &str) -> String {
    format!(
        "permission denied connecting to {pipe} ({raw}); ensure your user has access to the zerorgb socket"
    )
}

#[cfg(test)]
pub fn test_pipe_name(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(
        "{}/zerorgb-app-{tag}-{}-{nanos}.sock",
        std::env::temp_dir().display(),
        std::process::id()
    )
}
