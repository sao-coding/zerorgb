//! Windows Task Scheduler elevated daemon registration, HKCU autostart, UAC helpers, and
//! PawnIO installation.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;
use windows::core::BSTR;
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE,
    TASK_LOGON_INTERACTIVE_TOKEN, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2,
};
use windows::Win32::System::Variant::VARIANT;
use zerorgb_api::ErrorCode;

use crate::daemon::START_DAEMON_ARG;
use crate::error::{internal_key, ApiError, Result};

const AUTOSTART_TASK_NAME: &str = "ZeroRGB";
const ADMIN_TASK_REGISTER_ARG: &str = "--admin-task-register";
const ADMIN_TASK_DELETE_ARG: &str = "--admin-task-delete";
const ADMIN_AUTOSTART_FLAG: &str = "--autostart";
const ADMIN_OWNER_SID_ARG: &str = "--owner-sid";

const PAWNIO_LATEST_API: &str = "https://api.github.com/repos/namazso/PawnIO.Setup/releases/latest";
const PAWNIO_RELEASES_URL: &str = "https://github.com/namazso/PawnIO.Setup/releases";

fn permission_denied_key(key: &str, msg: &str) -> ApiError {
    ApiError::with_key(ErrorCode::PermissionDenied, key, msg)
}

/// Returns `true` if the current process has an elevated administrator token.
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

fn current_user_sid_string() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct LocalMem(HLOCAL);
    impl Drop for LocalMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    let mut token: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return None;
    }
    struct TokenHandle(HANDLE);
    impl Drop for TokenHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _guard = TokenHandle(token);

    let mut needed = 0u32;
    unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed);
    }
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        )
    } == 0
    {
        return None;
    }
    #[allow(clippy::cast_ptr_alignment)]
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let mut wide_sid: *mut u16 = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut wide_sid) } == 0
        || wide_sid.is_null()
    {
        return None;
    }
    let _sid_mem = LocalMem(wide_sid.cast());
    let mut len = 0usize;
    while unsafe { *wide_sid.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(wide_sid, len) };
    Some(String::from_utf16_lossy(slice))
}

fn is_valid_sid_string(sid: &str) -> bool {
    let Some(rest) = sid.strip_prefix("S-1-") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .split('-')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn build_task_sddl(owner_sid: &str) -> String {
    let mut sddl = String::from("D:P(A;;FA;;;BA)(A;;FA;;;SY)");
    if owner_sid != "S-1-5-18" && owner_sid != "S-1-5-32-544" {
        let _ = write!(sddl, "(A;;GRGX;;;{owner_sid})");
    }
    sddl
}

fn build_task_xml(exe: &Path, autostart_enabled: bool, owner_sid: &str) -> String {
    let exe_escaped = xml_escape(&exe.display().to_string());
    let enabled = if autostart_enabled { "true" } else { "false" };
    let sid_escaped = xml_escape(owner_sid);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
  <Triggers>\
    <LogonTrigger>\
      <Enabled>{enabled}</Enabled>\
      <UserId>{sid_escaped}</UserId>\
    </LogonTrigger>\
  </Triggers>\
  <Principals>\
    <Principal id=\"Author\">\
      <UserId>{sid_escaped}</UserId>\
      <LogonType>InteractiveToken</LogonType>\
      <RunLevel>HighestAvailable</RunLevel>\
    </Principal>\
  </Principals>\
  <Settings>\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
    <AllowHardTerminate>true</AllowHardTerminate>\
    <StartWhenAvailable>false</StartWhenAvailable>\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\
    <Enabled>true</Enabled>\
  </Settings>\
  <Actions Context=\"Author\">\
    <Exec>\
      <Command>{exe_escaped}</Command>\
      <Arguments>{START_DAEMON_ARG}</Arguments>\
    </Exec>\
  </Actions>\
</Task>"
    )
}

fn with_task_folder<T, F>(f: F) -> std::result::Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&ITaskFolder) -> std::result::Result<T, String> + Send + 'static,
{
    std::thread::spawn(move || {
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(|e| format!("CoInitializeEx failed: {e}"))?;
        }
        let _guard = ComGuard;

        let service: ITaskService =
            unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("CoCreateInstance(TaskScheduler) failed: {e}"))?;
        unsafe {
            service
                .Connect(
                    &VARIANT::default(),
                    &VARIANT::default(),
                    &VARIANT::default(),
                    &VARIANT::default(),
                )
                .map_err(|e| format!("ITaskService::Connect failed: {e}"))?;
        }
        let root = BSTR::from("\\");
        let folder = unsafe { service.GetFolder(&root) }
            .map_err(|e| format!("ITaskService::GetFolder failed: {e}"))?;
        f(&folder)
    })
    .join()
    .map_err(|_| "Task Scheduler worker thread panicked".to_owned())?
}

fn register_admin_task_elevated(
    exe: &Path,
    autostart_enabled: bool,
    owner_sid: &str,
) -> std::result::Result<(), String> {
    if !is_valid_sid_string(owner_sid) {
        return Err(format!("invalid owner SID: {owner_sid}"));
    }
    let xml = build_task_xml(exe, autostart_enabled, owner_sid);
    let sddl = build_task_sddl(owner_sid);
    with_task_folder(move |folder| {
        let name = BSTR::from(AUTOSTART_TASK_NAME);
        let xml_bstr = BSTR::from(&xml);
        let sddl_var = VARIANT::from(BSTR::from(&sddl));
        unsafe {
            folder
                .RegisterTask(
                    &name,
                    &xml_bstr,
                    TASK_CREATE_OR_UPDATE.0,
                    &VARIANT::default(),
                    &VARIANT::default(),
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &sddl_var,
                )
                .map_err(|e| format!("ITaskFolder::RegisterTask failed: {e}"))?;
        }
        Ok(())
    })
}

fn delete_admin_task_elevated() -> std::result::Result<(), String> {
    with_task_folder(|folder| {
        let name = BSTR::from(AUTOSTART_TASK_NAME);
        match unsafe { folder.DeleteTask(&name, 0) } {
            Ok(()) => Ok(()),
            Err(e) => {
                // ERROR_FILE_NOT_FOUND (0x80070002) means the task is already gone.
                if e.code().0 == -2147024894_i32 {
                    Ok(())
                } else {
                    Err(format!("ITaskFolder::DeleteTask failed: {e}"))
                }
            }
        }
    })
}

/// Whether a task definition (its XML) is the daemon launcher this build registers. A task with
/// the same name but another action (for example one left by an older version) does not count.
fn task_xml_is_daemon_launcher(xml: &str) -> bool {
    xml.contains(&format!("<Arguments>{START_DAEMON_ARG}</Arguments>"))
}

fn is_daemon_task(task: &IRegisteredTask) -> std::result::Result<bool, String> {
    let xml = unsafe { task.Xml() }.map_err(|e| e.to_string())?;
    Ok(task_xml_is_daemon_launcher(&xml.to_string()))
}

/// Replace the logon task of 0.3.2, which opened the app, with the daemon launcher. That task starts
/// the app elevated, so no UAC prompt is needed; without elevation this does nothing.
pub fn replace_legacy_task() {
    if !is_elevated() {
        return;
    }
    let is_legacy = with_task_folder(|folder| {
        let name = BSTR::from(AUTOSTART_TASK_NAME);
        let task = unsafe { folder.GetTask(&name) }.map_err(|e| e.to_string())?;
        Ok(!is_daemon_task(&task)?)
    });
    if is_legacy == Ok(true) {
        if let Err(e) = register_admin_task_via_uac(true) {
            eprintln!("error: {}", e.message);
        }
    }
}

/// Check whether the Task Scheduler daemon task exists, is enabled and launches the daemon.
pub fn schtasks_exists() -> bool {
    with_task_folder(|folder| {
        let name = BSTR::from(AUTOSTART_TASK_NAME);
        let task = unsafe { folder.GetTask(&name) }.map_err(|e| e.to_string())?;
        let enabled = unsafe { task.Enabled() }.map_err(|e| e.to_string())?;
        Ok(enabled.as_bool() && is_daemon_task(&task)?)
    })
    .unwrap_or(false)
}

/// Check whether the Task Scheduler daemon task exists and has an enabled logon trigger.
pub fn schtasks_autostart_enabled() -> bool {
    with_task_folder(|folder| {
        let name = BSTR::from(AUTOSTART_TASK_NAME);
        let task = unsafe { folder.GetTask(&name) }.map_err(|e| e.to_string())?;
        if !unsafe { task.Enabled() }
            .map_err(|e| e.to_string())?
            .as_bool()
            || !is_daemon_task(&task)?
        {
            return Ok(false);
        }
        let def = unsafe { task.Definition() }.map_err(|e| e.to_string())?;
        let triggers = unsafe { def.Triggers() }.map_err(|e| e.to_string())?;
        let mut count = 0i32;
        unsafe { triggers.Count(&raw mut count) }.map_err(|e| e.to_string())?;
        for idx in 1..=count {
            let trig = unsafe { triggers.get_Item(idx) }.map_err(|e| e.to_string())?;
            let mut ty = TASK_TRIGGER_TYPE2::default();
            unsafe { trig.Type(&raw mut ty) }.map_err(|e| e.to_string())?;
            let mut enabled = VARIANT_BOOL::default();
            unsafe { trig.Enabled(&raw mut enabled) }.map_err(|e| e.to_string())?;
            if ty == TASK_TRIGGER_LOGON && enabled.as_bool() {
                return Ok(true);
            }
        }
        Ok(false)
    })
    .unwrap_or(false)
}

/// Run the registered Task Scheduler task without UAC (allowed by its `(A;;GRGX;;;<owner>)` ACE).
pub fn schtasks_run() -> Result<()> {
    with_task_folder(|folder| {
        let name = BSTR::from(AUTOSTART_TASK_NAME);
        let task = unsafe { folder.GetTask(&name) }
            .map_err(|e| format!("ITaskFolder::GetTask failed: {e}"))?;
        unsafe { task.Run(&VARIANT::default()) }
            .map_err(|e| format!("IRegisteredTask::Run failed: {e}"))?;
        Ok(())
    })
    .map_err(|detail| {
        internal_key(
            "errors.daemon.startFailed",
            format!("failed to start scheduled task: {detail}"),
        )
        .with_param("detail", detail)
    })
}

fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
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

fn run_elevated_hidden_and_wait(args: &[String]) -> std::result::Result<u32, ApiError> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let exe = std::env::current_exe().map_err(|e| {
        internal_key(
            "errors.admin.relaunchFailed",
            format!("cannot resolve current executable: {e}"),
        )
        .with_param("detail", e.to_string())
    })?;
    let joined: String = args
        .iter()
        .map(|a| quote_windows_arg(a))
        .collect::<Vec<_>>()
        .join(" ");

    let verb = to_wide_null(std::ffi::OsStr::new("runas"));
    let file = to_wide_null(exe.as_os_str());
    let params = to_wide_null(std::ffi::OsStr::new(&joined));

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
            "errors.admin.relaunchFailed",
            format!("failed to launch elevated helper (win32 {err})"),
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
    Ok(exit_code)
}

/// Register (or update) the highest-privileges logon task via a single UAC prompt.
pub fn register_admin_task_via_uac(autostart: bool) -> Result<()> {
    let owner_sid = current_user_sid_string().ok_or_else(|| {
        internal_key(
            "errors.autostart.taskCreateFailed",
            "cannot resolve current user SID",
        )
        .with_param("detail", "OpenProcessToken/GetTokenInformation failed")
    })?;
    if is_elevated() {
        let exe = std::env::current_exe().map_err(|e| {
            internal_key(
                "errors.autostart.taskCreateFailed",
                format!("cannot resolve current executable: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
        return register_admin_task_elevated(&exe, autostart, &owner_sid).map_err(|detail| {
            internal_key(
                "errors.autostart.taskCreateFailed",
                format!("failed to create autostart scheduled task: {detail}"),
            )
            .with_param("detail", detail)
        });
    }

    let mut args = vec![
        ADMIN_TASK_REGISTER_ARG.to_owned(),
        ADMIN_OWNER_SID_ARG.to_owned(),
        owner_sid,
    ];
    if autostart {
        args.push(ADMIN_AUTOSTART_FLAG.to_owned());
    }
    let exit_code = run_elevated_hidden_and_wait(&args)?;
    if exit_code == 0 {
        Ok(())
    } else {
        let detail = format!("elevated helper exited with code {exit_code}");
        Err(internal_key(
            "errors.autostart.taskCreateFailed",
            format!("failed to create autostart scheduled task: {detail}"),
        )
        .with_param("detail", detail))
    }
}

/// Delete the highest-privileges logon task via a single UAC prompt.
pub fn delete_admin_task_via_uac() -> Result<()> {
    if !schtasks_exists() {
        return Ok(());
    }
    if is_elevated() {
        return delete_admin_task_elevated().map_err(|detail| {
            internal_key(
                "errors.autostart.taskDeleteFailed",
                format!("failed to remove autostart scheduled task: {detail}"),
            )
            .with_param("detail", detail)
        });
    }

    let exit_code = run_elevated_hidden_and_wait(&[ADMIN_TASK_DELETE_ARG.to_owned()])?;
    if exit_code == 0 {
        Ok(())
    } else {
        let detail = format!("elevated helper exited with code {exit_code}");
        Err(internal_key(
            "errors.autostart.taskDeleteFailed",
            format!("failed to remove autostart scheduled task: {detail}"),
        )
        .with_param("detail", detail))
    }
}

/// Fallback elevated daemon start (e.g., if no scheduled task is registered) via `runas` on
/// `zerorgb-app.exe --start-daemon`.
pub fn start_daemon_elevated_uac() -> Result<()> {
    let exit_code = run_elevated_hidden_and_wait(&[START_DAEMON_ARG.to_owned()])?;
    if exit_code == 0 {
        Ok(())
    } else {
        let detail = format!("elevated daemon launcher exited with code {exit_code}");
        Err(internal_key(
            "errors.daemon.startFailed",
            format!("failed to start elevated background service: {detail}"),
        )
        .with_param("detail", detail))
    }
}

/// Handle elevated Task Scheduler helper flags (`--admin-task-register`, `--admin-task-delete`)
/// before Tauri initialization.
pub fn run_admin_helper_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == ADMIN_TASK_REGISTER_ARG) {
        let autostart = args.iter().any(|a| a == ADMIN_AUTOSTART_FLAG);
        let owner_sid = args
            .windows(2)
            .find(|w| w[0] == ADMIN_OWNER_SID_ARG)
            .map(|w| w[1].clone())
            .or_else(current_user_sid_string);
        let res = match (std::env::current_exe(), owner_sid) {
            (Ok(exe), Some(sid)) => register_admin_task_elevated(&exe, autostart, &sid),
            (Err(e), _) => Err(format!("cannot resolve current_exe: {e}")),
            (_, None) => Err("cannot resolve owner SID".to_owned()),
        };
        return Some(match res {
            Ok(()) => 0,
            Err(e) => {
                tracing::error!("admin-task-register failed: {e}");
                1
            }
        });
    }
    if args.iter().any(|a| a == ADMIN_TASK_DELETE_ARG) {
        return Some(match delete_admin_task_elevated() {
            Ok(()) => 0,
            Err(e) => {
                tracing::error!("admin-task-delete failed: {e}");
                1
            }
        });
    }
    None
}

pub fn standard_autostart_is_enabled(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

pub fn standard_autostart_set(app: &AppHandle, enabled: bool) -> Result<()> {
    let mgr = app.autolaunch();
    let is_on = mgr.is_enabled().unwrap_or(false);
    if enabled && !is_on {
        mgr.enable().map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to enable registry autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    } else if !enabled && is_on {
        mgr.disable().map_err(|e| {
            internal_key(
                "errors.autostart.registryFailed",
                format!("failed to disable registry autostart: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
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

/// Fetch the latest `PawnIO_setup.exe` release from GitHub, verify its SHA256 digest and
/// Authenticode signature, and save it to `%TEMP%`.
fn download_pawnio_installer() -> Result<PathBuf> {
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
fn run_pawnio_installer_elevated(installer: &Path) -> Result<u32> {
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

/// Download PawnIO and install it with a UAC prompt; returns the exit code of the installer.
pub fn install_pawnio() -> Result<u32> {
    let installer = download_pawnio_installer()?;
    let result = run_pawnio_installer_elevated(&installer);
    let _ = std::fs::remove_file(&installer);
    result
}

/// Headless PawnIO installer entry point invoked by the NSIS hook (`--install-pawnio`).
/// Returns the installer's exit code (0 or 3010 on success, non-zero on failure).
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_task_sddl_with_owner_grgx_and_no_iu() {
        let sid = "S-1-5-21-100-200-300-1001";
        let sddl = build_task_sddl(sid);
        assert_eq!(
            sddl,
            "D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;S-1-5-21-100-200-300-1001)"
        );
        assert!(!sddl.contains("IU"));
        assert!(!sddl.contains("AU"));
    }

    #[test]
    fn only_start_daemon_tasks_count_as_daemon_launcher() {
        let ours = build_task_xml(
            Path::new(r"C:\Program Files\zerorgb\zerorgb-app.exe"),
            true,
            "S-1-5-21-100-200-300-1001",
        );
        assert!(task_xml_is_daemon_launcher(&ours));
        let old = "<Exec><Command>\"D:\\zerorgb\\zerorgb-app.exe\"</Command><Arguments>--minimized</Arguments></Exec>";
        assert!(!task_xml_is_daemon_launcher(old));
    }

    #[test]
    fn validates_sid_strings() {
        assert!(is_valid_sid_string("S-1-5-21-123-456-789-1000"));
        assert!(!is_valid_sid_string(""));
        assert!(!is_valid_sid_string("S-1-5-21-bad)"));
        assert!(!is_valid_sid_string("S-1-"));
    }

    #[test]
    fn builds_task_xml_with_escaped_exe_and_start_daemon_arg() {
        let xml = build_task_xml(
            Path::new(r"C:\Program Files\zerorgb\zerorgb-app.exe"),
            true,
            "S-1-5-21-1-2-3-1000",
        );
        assert!(xml.contains("<Command>C:\\Program Files\\zerorgb\\zerorgb-app.exe</Command>"));
        assert!(xml.contains("<Arguments>--start-daemon</Arguments>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<Enabled>true</Enabled>"));

        let disabled = build_task_xml(Path::new(r"C:\a&b\app.exe"), false, "S-1-5-21-1-2-3-1000");
        assert!(disabled.contains("<Command>C:\\a&amp;b\\app.exe</Command>"));
        assert!(disabled.contains("<Enabled>false</Enabled>"));
    }
}
