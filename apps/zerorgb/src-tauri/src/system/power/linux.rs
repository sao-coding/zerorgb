//! Sleep and resume come from logind, the display state from the X server or the kernel.

use std::sync::{Arc, OnceLock};
use zerorgb_runtime::Runtime;

mod display;
mod logind;

static RUNTIME: OnceLock<Arc<Runtime>> = OnceLock::new();

pub(super) fn spawn(rt: Arc<Runtime>, off_on_display_sleep: bool) {
    let _ = RUNTIME.set(Arc::clone(&rt));
    display::set_enabled(&rt, off_on_display_sleep);
    logind::spawn(rt);
}

pub(super) fn set_display_off_enabled(enabled: bool) {
    if let Some(rt) = RUNTIME.get() {
        display::set_enabled(rt, enabled);
    }
}
