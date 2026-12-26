use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// End of the HTML renderer's file name in a release.
pub const RENDERER_ASSET_SUFFIX: &str = "linux-x64";

pub fn make_executable(file: &Path) -> std::io::Result<()> {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}
