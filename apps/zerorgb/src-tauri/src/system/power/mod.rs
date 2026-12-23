//! System sleep/resume and console display state listener.

mod lighting;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

use std::sync::Arc;
use zerorgb_runtime::Runtime;

pub fn spawn_power_listener(rt: Arc<Runtime>, off_on_display_sleep: bool) {
    platform::spawn(rt, off_on_display_sleep);
}

pub fn set_display_off_enabled(enabled: bool) {
    platform::set_display_off_enabled(enabled);
}
