//! Not supported yet.

use tokio::sync::mpsc;

pub(super) struct HookHandle;

impl HookHandle {
    pub(super) fn stop(self) {}
}

pub(super) fn start_hook(_sender: mpsc::UnboundedSender<Option<String>>) -> Option<HookHandle> {
    None
}

pub(super) fn list_processes() -> Vec<String> {
    Vec::new()
}
