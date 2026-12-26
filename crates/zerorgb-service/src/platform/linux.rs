use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

/// End of the HTML renderer's file name in a release.
pub const RENDERER_ASSET_SUFFIX: &str = "linux-x64";

pub fn make_executable(file: &Path) -> std::io::Result<()> {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}

pub(crate) struct EndSessionGuard;

impl EndSessionGuard {
    pub(crate) fn signal_shutdown_complete(&self) {}
}

pub(crate) fn register_end_session_handler(
    _on_end_session: Arc<dyn Fn() -> bool + Send + Sync>,
) -> EndSessionGuard {
    EndSessionGuard
}
