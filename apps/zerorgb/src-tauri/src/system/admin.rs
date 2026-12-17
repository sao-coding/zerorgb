//! Windows elevation (UAC), Task Scheduler autostart, and PawnIO installer helpers.

use std::path::{Path, PathBuf};

use crate::error::{internal_key, permission_denied_key, Result};

pub const AUTOSTART_TASK_NAME: &str = "ZeroRGB";
pub const AUTOSTART_ARG: &str = "--minimized";

pub const PAWNIO_VERSION: &str = "2.2.0";
pub const PAWNIO_DOWNLOAD_URL: &str =
    "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe";
pub const PAWNIO_SHA256: &str = "1F519A22E47187F70A1379A48CA604981C4FCF694F4E65B734AAA74A9FBA3032";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Returns `true` if the current process has an elevated administrator token.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

/// Quote a single argument for a Windows command line string.
#[cfg(windows)]
fn quote_windows_arg(arg: &std::ffi::OsStr) -> String {
    let s = arg.to_string_lossy();
    if !s.is_empty() && !s.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return s.into_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0usize;
    for ch in s.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(ch);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(windows)]
fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Relaunch the current executable with administrator privileges (`ShellExecuteW` `runas`),
/// preserving all original command-line arguments.
#[cfg(windows)]
pub fn relaunch_as_admin() -> Result<()> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_CANCELLED};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe().map_err(|e| {
        internal_key(
            "errors.admin.relaunchFailed",
            format!("cannot resolve current executable: {e}"),
        )
        .with_param("detail", e.to_string())
    })?;
    let params = std::env::args_os()
        .skip(1)
        .map(|a| quote_windows_arg(&a))
        .collect::<Vec<_>>()
        .join(" ");

    let verb = to_wide_null(std::ffi::OsStr::new("runas"));
    let file = to_wide_null(exe.as_os_str());
    let params_w = to_wide_null(std::ffi::OsStr::new(&params));

    let res = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            if params.is_empty() {
                std::ptr::null()
            } else {
                params_w.as_ptr()
            },
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = res as isize;
    if code > 32 {
        return Ok(());
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_CANCELLED || code == 5 {
        return Err(permission_denied_key(
            "errors.admin.uacCancelled",
            "Administrator elevation was cancelled by the user",
        ));
    }
    Err(internal_key(
        "errors.admin.relaunchFailed",
        format!("failed to relaunch as administrator (code {code}, win32 {err})"),
    )
    .with_param("detail", format!("code {code}, win32 {err}")))
}

#[cfg(not(windows))]
pub fn relaunch_as_admin() -> Result<()> {
    Err(internal_key(
        "errors.admin.relaunchFailed",
        "administrator elevation is only supported on Windows",
    ))
}

/// Check whether the Task Scheduler autostart task exists.
#[cfg(windows)]
pub fn schtasks_exists() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks")
        .args(["/Query", "/TN", AUTOSTART_TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(not(windows))]
pub fn schtasks_exists() -> bool {
    false
}

/// Create or update the Task Scheduler autostart task with highest privileges.
#[cfg(windows)]
pub fn schtasks_create(exe: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    if !is_elevated() {
        return Err(permission_denied_key(
            "errors.autostart.requiresAdmin",
            "Administrator privileges are required to register elevated autostart",
        ));
    }
    let tr = format!("\"{}\" {}", exe.display(), AUTOSTART_ARG);
    let output = std::process::Command::new("schtasks")
        .args([
            "/Create",
            "/F",
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
            "/TN",
            AUTOSTART_TASK_NAME,
            "/TR",
            &tr,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| {
            internal_key(
                "errors.autostart.taskCreateFailed",
                format!("failed to run schtasks: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            stderr
        };
        return Err(internal_key(
            "errors.autostart.taskCreateFailed",
            format!("failed to create autostart scheduled task: {detail}"),
        )
        .with_param("detail", detail));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn schtasks_create(_exe: &Path) -> Result<()> {
    Ok(())
}

/// Delete the Task Scheduler autostart task if it exists.
#[cfg(windows)]
pub fn schtasks_delete() -> Result<()> {
    use std::os::windows::process::CommandExt;
    if !schtasks_exists() {
        return Ok(());
    }
    let output = std::process::Command::new("schtasks")
        .args(["/Delete", "/F", "/TN", AUTOSTART_TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| {
            internal_key(
                "errors.autostart.taskDeleteFailed",
                format!("failed to run schtasks: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            stderr
        };
        return Err(internal_key(
            "errors.autostart.taskDeleteFailed",
            format!("failed to remove autostart scheduled task: {detail}"),
        )
        .with_param("detail", detail));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn schtasks_delete() -> Result<()> {
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02X}");
    }
    out
}

/// Download `PawnIO_setup.exe` into `%TEMP%` and verify its SHA256 hash.
/// Reuses a cached temp file if its SHA256 already matches.
pub fn download_pawnio_installer() -> Result<PathBuf> {
    let dest = std::env::temp_dir().join(format!("zerorgb-PawnIO_setup-{PAWNIO_VERSION}.exe"));
    if let Ok(existing) = std::fs::read(&dest) {
        if sha256_hex(&existing).eq_ignore_ascii_case(PAWNIO_SHA256) {
            return Ok(dest);
        }
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .build()
        .into();
    let mut resp = agent.get(PAWNIO_DOWNLOAD_URL).call().map_err(|e| {
        internal_key(
            "errors.pawnio.downloadFailed",
            format!("failed to download PawnIO installer: {e}"),
        )
        .with_param("detail", e.to_string())
    })?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(32 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| {
            internal_key(
                "errors.pawnio.downloadFailed",
                format!("failed to read PawnIO installer response: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;

    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(PAWNIO_SHA256) {
        return Err(internal_key(
            "errors.pawnio.checksumMismatch",
            format!("PawnIO installer SHA256 mismatch (got {actual})"),
        ));
    }

    std::fs::write(&dest, &bytes).map_err(|e| {
        internal_key(
            "errors.pawnio.downloadFailed",
            format!("failed to write PawnIO installer: {e}"),
        )
        .with_param("detail", e.to_string())
    })?;
    Ok(dest)
}

/// Run `PawnIO_setup.exe -install -silent` elevated via UAC and wait for it to finish.
/// Exit codes 0 and 3010 (reboot required) are treated as success.
#[cfg(windows)]
pub fn run_pawnio_installer_elevated(installer: &Path) -> Result<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let verb = to_wide_null(std::ffi::OsStr::new("runas"));
    let file = to_wide_null(installer.as_os_str());
    let params = to_wide_null(std::ffi::OsStr::new("-install -silent"));

    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.nShow = SW_HIDE;

    let ok = unsafe { ShellExecuteExW(&raw mut sei) };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        if err == ERROR_CANCELLED {
            return Err(permission_denied_key(
                "errors.admin.uacCancelled",
                "Administrator elevation was cancelled by the user",
            ));
        }
        return Err(internal_key(
            "errors.pawnio.installFailed",
            format!("failed to launch PawnIO installer (win32 {err})"),
        )
        .with_param("detail", format!("win32 {err}")));
    }

    let mut exit_code: u32 = 0;
    if !sei.hProcess.is_null() {
        unsafe {
            WaitForSingleObject(sei.hProcess, INFINITE);
            GetExitCodeProcess(sei.hProcess, &raw mut exit_code);
            CloseHandle(sei.hProcess);
        }
    }

    if exit_code == 0 || exit_code == 3010 {
        Ok(exit_code)
    } else {
        Err(internal_key(
            "errors.pawnio.installFailed",
            format!("PawnIO installer exited with code {exit_code}"),
        )
        .with_param("detail", format!("exit code {exit_code}")))
    }
}

#[cfg(not(windows))]
pub fn run_pawnio_installer_elevated(_installer: &Path) -> Result<u32> {
    Err(internal_key(
        "errors.pawnio.installFailed",
        "PawnIO is only supported on Windows",
    ))
}
