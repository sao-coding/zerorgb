use std::process::{Child, Command};
use zerorgb_core::Error;

pub const RENDERER_EXE_NAME: &str = "zerorgb-html-renderer";

/// Shown once when RAM RGB detection has no access to the SMBus.
pub const SMBUS_DENIED_ALERT: &str =
    "RAM RGB control needs access to /dev/i2c-*; install the zerorgb udev rules";

/// Alert for a device that the system does not let us open.
pub fn device_denied_alert(plugin: &str, path: &str, err: &Error) -> String {
    format!("{plugin}: cannot open {path} ({err})")
}

/// Programs have no console window of their own here.
pub fn without_console(_cmd: &mut Command) {}

/// Starts a helper with a lower priority than the programs the user works with. It ends by itself
/// when this process does, because that closes its input.
pub fn spawn_in_background(cmd: &mut Command) -> std::io::Result<Child> {
    let child = cmd.spawn()?;
    let pid = rustix::process::Pid::from_child(&child);
    if let Err(e) = rustix::process::setpriority_process(Some(pid), 5) {
        tracing::debug!("cannot lower the priority of process {}: {e}", child.id());
    }
    Ok(child)
}
