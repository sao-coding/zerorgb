use std::process::{Child, Command};
use zerorgb_core::Error;

pub const RENDERER_EXE_NAME: &str = "zerorgb-html-renderer";

/// Shown once when RAM RGB detection has no access to the SMBus.
pub const SMBUS_DENIED_ALERT: &str = "RAM RGB control has no access to the SMBus";

/// Alert for a device that the system does not let us open.
pub fn device_denied_alert(plugin: &str, path: &str, err: &Error) -> String {
    format!("{plugin}: cannot open {path} ({err})")
}

/// Programs have no console window of their own.
pub fn without_console(_cmd: &mut Command) {}

pub fn in_background(_cmd: &mut Command) {}

/// Ends `child` when this process ends, even if it crashes.
pub fn end_with_this_process(_child: &Child) -> bool {
    false
}
