use std::process::{Child, Command};
use zerorgb_api::{AlertLevel, Event};
use zerorgb_core::Error;

pub const RENDERER_EXE_NAME: &str = "zerorgb-html-renderer";

/// Shown once when RAM RGB detection has no access to the SMBus.
pub const SMBUS_DENIED_ALERT: &str =
    "RAM RGB control needs access to /dev/i2c-*; install the zerorgb udev rules";

/// Alert when RAM RGB detection has no SMBus access.
pub fn smbus_denied_alert(detail: &str) -> Event {
    let mut ev = Event::alert_with_key(
        AlertLevel::Warning,
        "alerts.smbus.udevRequired",
        SMBUS_DENIED_ALERT,
    );
    if !detail.is_empty() {
        ev = ev.with_param("error", detail);
    }
    ev
}

/// Alert for a device that the system does not let us open.
pub fn device_denied_alert(plugin: &str, path: &str, err: &Error) -> Event {
    let err_s = err.to_string();
    let lower = err_s.to_ascii_lowercase();
    let in_use = lower.contains("another program") || lower.ends_with("is in use");
    let (key, message) = if in_use {
        (
            "alerts.device.inUseLinux",
            format!("{plugin}: {path} is in use by another program ({err_s})"),
        )
    } else {
        (
            "alerts.device.noAccessLinux",
            format!("{plugin}: cannot open {path} ({err_s})"),
        )
    };
    Event::alert_with_key(AlertLevel::Warning, key, message).with_params([
        ("plugin", plugin),
        ("path", path),
        ("error", err_s.as_str()),
    ])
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
