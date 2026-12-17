//! Windows elevation (UAC), Task Scheduler autostart, and PawnIO installer helpers.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{internal_key, permission_denied_key, Result};

pub const AUTOSTART_TASK_NAME: &str = "ZeroRGB";
pub const AUTOSTART_ARG: &str = "--minimized";
pub const RELAUNCH_FROM_ARG: &str = "--relaunch-from";
pub const INSTALL_PAWNIO_ARG: &str = "--install-pawnio";

pub const PAWNIO_LATEST_API: &str =
    "https://api.github.com/repos/namazso/PawnIO.Setup/releases/latest";
pub const PAWNIO_RELEASES_URL: &str = "https://github.com/namazso/PawnIO.Setup/releases";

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

/// Parse `--relaunch-from <pid>` from command-line arguments, if present.
pub fn parse_relaunch_from_arg() -> Option<u32> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == RELAUNCH_FROM_ARG {
            return args.next().and_then(|v| v.parse::<u32>().ok());
        }
        if let Some(rest) = arg.strip_prefix(&format!("{RELAUNCH_FROM_ARG}=")) {
            return rest.parse::<u32>().ok();
        }
    }
    None
}

/// Wait up to `timeout` for the previous process (`pid`) to exit before initializing
/// `tauri-plugin-single-instance`, preventing a race during `runas` relaunch.
#[cfg(windows)]
pub fn wait_for_parent_exit(pid: u32, timeout: Duration) {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    tracing::info!(
        parent_pid = pid,
        timeout_ms = timeout.as_millis() as u64,
        "waiting for previous process to exit before single-instance init"
    );
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        tracing::info!(parent_pid = pid, "previous process has already exited");
        return;
    }
    let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    let wait = unsafe { WaitForSingleObject(handle, ms) };
    unsafe {
        CloseHandle(handle);
    }
    if wait == WAIT_OBJECT_0 {
        tracing::info!(parent_pid = pid, "previous process exited cleanly");
    } else if wait == WAIT_TIMEOUT {
        tracing::warn!(
            parent_pid = pid,
            "timed out waiting for previous process to exit"
        );
    } else {
        tracing::warn!(parent_pid = pid, wait, "wait for previous process returned");
    }
}

#[cfg(not(windows))]
pub fn wait_for_parent_exit(_pid: u32, _timeout: Duration) {}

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
/// preserving all original command-line arguments and passing `--relaunch-from <pid>`.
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

    let mut filtered_args: Vec<String> = Vec::new();
    let mut raw_args = std::env::args_os().skip(1);
    while let Some(arg) = raw_args.next() {
        let lossy = arg.to_string_lossy();
        if lossy == RELAUNCH_FROM_ARG {
            let _ = raw_args.next();
            continue;
        }
        if lossy.starts_with(&format!("{RELAUNCH_FROM_ARG}=")) {
            continue;
        }
        filtered_args.push(quote_windows_arg(&arg));
    }
    let self_pid = std::process::id();
    filtered_args.push(RELAUNCH_FROM_ARG.to_owned());
    filtered_args.push(self_pid.to_string());
    let params = filtered_args.join(" ");

    tracing::info!(
        pid = self_pid,
        exe = %exe.display(),
        params = %params,
        "launching elevated process via ShellExecuteW runas"
    );

    let verb = to_wide_null(std::ffi::OsStr::new("runas"));
    let file = to_wide_null(exe.as_os_str());
    let params_w = to_wide_null(std::ffi::OsStr::new(&params));

    let res = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params_w.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = res as isize;
    if code > 32 {
        tracing::info!(pid = self_pid, "ShellExecuteW runas succeeded");
        return Ok(());
    }
    let err = unsafe { GetLastError() };
    tracing::warn!(
        pid = self_pid,
        code,
        win32 = err,
        "ShellExecuteW runas failed"
    );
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

fn fetch_latest_pawnio_asset(agent: &ureq::Agent) -> Result<(String, String, String)> {
    let lookup_err = |detail: String| {
        internal_key(
            "errors.pawnio.releaseLookupFailed",
            format!(
                "failed to look up latest PawnIO release ({detail}); download from {PAWNIO_RELEASES_URL}"
            ),
        )
        .with_param("detail", detail)
        .with_param("url", PAWNIO_RELEASES_URL)
    };

    let mut resp = agent
        .get(PAWNIO_LATEST_API)
        .header("User-Agent", "zerorgb")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| lookup_err(e.to_string()))?;

    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| lookup_err(e.to_string()))?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| lookup_err(e.to_string()))?;

    let tag = json["tag_name"].as_str().unwrap_or("latest").to_owned();
    let assets = json["assets"]
        .as_array()
        .ok_or_else(|| lookup_err("missing assets array in GitHub release".into()))?;

    let asset = assets
        .iter()
        .find(|a| a["name"].as_str() == Some("PawnIO_setup.exe"))
        .ok_or_else(|| lookup_err("PawnIO_setup.exe asset not found in latest release".into()))?;

    let download_url = asset["browser_download_url"]
        .as_str()
        .ok_or_else(|| lookup_err("missing browser_download_url".into()))?
        .to_owned();

    let digest = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or_else(|| lookup_err("missing sha256 digest in release asset".into()))?
        .to_owned();

    Ok((download_url, digest, tag))
}

/// Verify the Authenticode signature of `path` using `WinVerifyTrust` and return the signer name.
#[cfg(windows)]
fn verify_authenticode_signature(path: &Path) -> Result<String> {
    use windows_sys::Win32::Security::WinTrust::{
        WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
        WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE,
        WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };

    let path_w = to_wide_null(path.as_os_str());
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path_w.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };

    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        pPolicyCallbackData: std::ptr::null_mut(),
        pSIPClientData: std::ptr::null_mut(),
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &raw mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        hWVTStateData: std::ptr::null_mut(),
        pwszURLReference: std::ptr::null_mut(),
        dwProvFlags: 0,
        dwUIContext: 0,
        pSignatureSettings: std::ptr::null_mut(),
    };

    let status = unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &raw mut action,
            (&raw mut data).cast(),
        )
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &raw mut action,
            (&raw mut data).cast(),
        );
    }

    if status != 0 {
        return Err(internal_key(
            "errors.pawnio.signatureInvalid",
            format!("PawnIO installer Authenticode signature verification failed (0x{status:08X})"),
        )
        .with_param("detail", format!("0x{status:08X}"))
        .with_param("url", PAWNIO_RELEASES_URL));
    }

    let signer = extract_authenticode_signer(&path_w).unwrap_or_else(|| "Verified Signer".into());
    tracing::info!(signer = %signer, path = %path.display(), "PawnIO installer Authenticode signature verified");
    Ok(signer)
}

#[cfg(windows)]
fn extract_authenticode_signer(path_w: &[u16]) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW,
        CryptMsgClose, CryptMsgGetParam, CryptQueryObject, CERT_FIND_SUBJECT_CERT, CERT_INFO,
        CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_INFO,
        CMSG_SIGNER_INFO_PARAM, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };

    unsafe {
        let mut store = std::ptr::null_mut();
        let mut msg = std::ptr::null_mut();
        let ok = CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            path_w.as_ptr().cast(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut store,
            &raw mut msg,
            std::ptr::null_mut(),
        );
        if ok == 0 || store.is_null() || msg.is_null() {
            if !store.is_null() {
                CertCloseStore(store, 0);
            }
            if !msg.is_null() {
                CryptMsgClose(msg);
            }
            return None;
        }

        let mut size: u32 = 0;
        let _ = CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            std::ptr::null_mut(),
            &raw mut size,
        );
        let mut buf = vec![0u8; size as usize];
        let got = if size > 0 {
            CryptMsgGetParam(
                msg,
                CMSG_SIGNER_INFO_PARAM,
                0,
                buf.as_mut_ptr().cast(),
                &raw mut size,
            )
        } else {
            0
        };
        let mut out = None;
        if got != 0 && buf.len() >= std::mem::size_of::<CMSG_SIGNER_INFO>() {
            let signer_info = std::ptr::read_unaligned(buf.as_ptr().cast::<CMSG_SIGNER_INFO>());
            let mut cert_info: CERT_INFO = std::mem::zeroed();
            cert_info.Issuer = signer_info.Issuer;
            cert_info.SerialNumber = signer_info.SerialNumber;
            let cert = CertFindCertificateInStore(
                store,
                X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                0,
                CERT_FIND_SUBJECT_CERT,
                (&raw const cert_info).cast(),
                std::ptr::null(),
            );
            if !cert.is_null() {
                let mut name_buf = [0u16; 256];
                let len = CertGetNameStringW(
                    cert,
                    CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    0,
                    std::ptr::null(),
                    name_buf.as_mut_ptr(),
                    name_buf.len() as u32,
                );
                if len > 1 {
                    out = Some(String::from_utf16_lossy(&name_buf[..(len as usize - 1)]));
                }
                CertFreeCertificateContext(cert);
            }
        }
        CertCloseStore(store, 0);
        CryptMsgClose(msg);
        out
    }
}

#[cfg(not(windows))]
fn verify_authenticode_signature(_path: &Path) -> Result<String> {
    Ok("non-windows".into())
}

/// Fetch the latest `PawnIO_setup.exe` release from GitHub, verify its SHA256 digest and
/// Authenticode signature, and save it to `%TEMP%`.
pub fn download_pawnio_installer() -> Result<PathBuf> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();

    let (download_url, expected_sha256, tag) = fetch_latest_pawnio_asset(&agent)?;
    tracing::info!(version = %tag, url = %download_url, "downloading PawnIO installer");

    let sanitized_tag: String = tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dest = std::env::temp_dir().join(format!("zerorgb-PawnIO_setup-{sanitized_tag}.exe"));

    let mut resp = agent
        .get(&download_url)
        .header("User-Agent", "zerorgb")
        .call()
        .map_err(|e| {
            internal_key(
                "errors.pawnio.downloadFailed",
                format!("failed to download PawnIO installer: {e}"),
            )
            .with_param("detail", e.to_string())
            .with_param("url", PAWNIO_RELEASES_URL)
        })?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| {
            internal_key(
                "errors.pawnio.downloadFailed",
                format!("failed to read PawnIO installer response: {e}"),
            )
            .with_param("detail", e.to_string())
            .with_param("url", PAWNIO_RELEASES_URL)
        })?;

    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(&expected_sha256) {
        return Err(internal_key(
            "errors.pawnio.checksumMismatch",
            format!("PawnIO installer SHA256 mismatch (expected {expected_sha256}, got {actual})"),
        )
        .with_param("url", PAWNIO_RELEASES_URL));
    }

    std::fs::write(&dest, &bytes).map_err(|e| {
        internal_key(
            "errors.pawnio.downloadFailed",
            format!("failed to write PawnIO installer: {e}"),
        )
        .with_param("detail", e.to_string())
        .with_param("url", PAWNIO_RELEASES_URL)
    })?;

    if let Err(e) = verify_authenticode_signature(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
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

/// Headless PawnIO installer entry point invoked by the NSIS hook (`--install-pawnio`).
/// Returns the installer's exit code (0 or 3010 on success, non-zero on failure).
#[cfg(windows)]
pub fn install_pawnio_headless() -> i32 {
    let installer = match download_pawnio_installer() {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("PawnIO download/verify failed: {}", e.message);
            return 1;
        }
    };
    let status = std::process::Command::new(&installer)
        .args(["-install", "-silent"])
        .status();
    let _ = std::fs::remove_file(&installer);
    match status {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            tracing::error!("failed to execute PawnIO installer: {e}");
            1
        }
    }
}

#[cfg(not(windows))]
pub fn install_pawnio_headless() -> i32 {
    1
}
