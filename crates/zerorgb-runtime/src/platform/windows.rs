use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::sync::OnceLock;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use zerorgb_api::{AlertLevel, Event};
use zerorgb_core::Error;

pub const RENDERER_EXE_NAME: &str = "zerorgb-html-renderer.exe";

/// Shown once when RAM RGB detection has no access to the SMBus.
pub const SMBUS_DENIED_ALERT: &str = "RAM RGB control via PawnIO requires administrator privileges";

/// Alert when RAM RGB detection has no SMBus access.
pub fn smbus_denied_alert(detail: &str) -> Event {
    let mut ev = Event::alert_with_key(
        AlertLevel::Warning,
        "alerts.smbus.adminRequired",
        SMBUS_DENIED_ALERT,
    );
    if !detail.is_empty() {
        ev = ev.with_param("error", detail);
    }
    ev
}

/// No console at all, so Windows does not start a `conhost.exe` for the child. Stdio still works
/// through the pipes the caller sets up.
const DETACHED_PROCESS: u32 = 0x0000_0008;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// Alert for a device that the system does not let us open.
pub fn device_denied_alert(plugin: &str, path: &str, err: &Error) -> Event {
    let err_s = err.to_string();
    Event::alert_with_key(
        AlertLevel::Warning,
        "alerts.device.inUseWindows",
        format!("{plugin}: {path} is in use by another program ({err_s})"),
    )
    .with_params([
        ("plugin", plugin),
        ("path", path),
        ("error", err_s.as_str()),
    ])
}

/// Keeps a console program from opening a window.
pub fn without_console(cmd: &mut Command) {
    cmd.creation_flags(DETACHED_PROCESS);
}

/// Starts a helper with a lower priority than the programs the user works with. It ends when this
/// process does, even after a crash.
pub fn spawn_in_background(cmd: &mut Command) -> std::io::Result<Child> {
    cmd.creation_flags(DETACHED_PROCESS | BELOW_NORMAL_PRIORITY_CLASS);
    let child = cmd.spawn()?;
    if !end_with_this_process(&child) {
        tracing::debug!("no job object for process {}", child.id());
    }
    Ok(child)
}

fn job_handle() -> Option<usize> {
    static JOB: OnceLock<Option<usize>> = OnceLock::new();
    *JOB.get_or_init(|| unsafe {
        let h = CreateJobObjectW(None, None).ok()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            h,
            JobObjectExtendedLimitInformation,
            std::ptr::addr_of!(info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .is_ok();
        ok.then_some(h.0 as usize)
    })
}

fn end_with_this_process(child: &Child) -> bool {
    let Some(h) = job_handle() else {
        return false;
    };
    unsafe { AssignProcessToJobObject(HANDLE(h as *mut _), HANDLE(child.as_raw_handle())).is_ok() }
}
