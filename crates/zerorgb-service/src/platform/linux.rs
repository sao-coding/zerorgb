use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

/// End of the HTML renderer's file name in a release.
pub const RENDERER_ASSET_SUFFIX: &str = "linux-x64";

pub fn make_executable(file: &Path) -> std::io::Result<()> {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}

/// Linux does not support Windows-style elevation.
pub fn is_elevated() -> bool {
    false
}

/// A program of the system. An AppImage points its own process at the libraries and data it brings
/// along, and other programs fail with those.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) fn system_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    for (name, value) in app_image_variables() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
}

/// The environment variables an AppImage changed, with the value they have outside of it.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
fn app_image_variables() -> Vec<(OsString, Option<String>)> {
    let Ok(app_dir) = std::env::var("APPDIR") else {
        return Vec::new();
    };
    std::env::vars_os()
        .filter_map(|(name, value)| {
            let value = without_app_dir(value.to_str()?, &app_dir)?;
            Some((name, (!value.is_empty()).then_some(value)))
        })
        // Forced to a theme that every AppImage has.
        .chain([("GTK_THEME".into(), None)])
        .collect()
}

/// `value` without the paths inside `app_dir`; `None` when there are none.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
fn without_app_dir(value: &str, app_dir: &str) -> Option<String> {
    if app_dir.is_empty() || !value.contains(app_dir) {
        return None;
    }
    let rest: Vec<&str> = value
        .split(':')
        .filter(|path| !path.is_empty() && !path.starts_with(app_dir))
        .collect();
    Some(rest.join(":"))
}

pub(crate) struct EndSessionGuard;

impl EndSessionGuard {
    #[allow(clippy::unused_self)]
    pub(crate) fn signal_shutdown_complete(&self) {}
}

pub(crate) fn register_end_session_handler(
    _on_end_session: Arc<dyn Fn() -> bool + Send + Sync>,
) -> EndSessionGuard {
    EndSessionGuard
}

#[cfg(test)]
mod tests {
    use super::without_app_dir;

    #[test]
    fn system_programs_do_not_see_the_app_image() {
        let app = "/tmp/.mount_zeroXY";
        let clean = |value| without_app_dir(value, app);
        assert_eq!(clean("/usr/bin:/bin"), None);
        assert_eq!(
            clean("/tmp/.mount_zeroXY/usr/bin/:/usr/bin:/bin").as_deref(),
            Some("/usr/bin:/bin")
        );
        // An empty entry would mean the current directory.
        assert_eq!(clean("/tmp/.mount_zeroXY/usr/lib/:").as_deref(), Some(""));
        assert_eq!(without_app_dir("/usr/bin", ""), None);
    }
}
