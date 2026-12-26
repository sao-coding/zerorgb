use std::path::Path;

/// End of the HTML renderer's file name in a release.
pub const RENDERER_ASSET_SUFFIX: &str = "x64.exe";

/// Every file can be started on Windows.
#[allow(clippy::unnecessary_wraps)] // same signature as on Linux
pub fn make_executable(_file: &Path) -> std::io::Result<()> {
    Ok(())
}
