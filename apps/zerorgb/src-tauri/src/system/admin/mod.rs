//! Administrator elevation, elevated autostart, and the PawnIO driver. All of it only exists on
//! Windows; elsewhere the queries say "no" and the actions fail.

#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use self::unsupported as platform;
#[cfg(windows)]
use self::windows as platform;

pub use platform::{
    install_pawnio, install_pawnio_headless, is_elevated, relaunch_as_admin, schtasks_create,
    schtasks_delete, schtasks_exists, wait_for_parent_exit,
};

pub const AUTOSTART_ARG: &str = "--minimized";
pub const RELAUNCH_FROM_ARG: &str = "--relaunch-from";
pub const INSTALL_PAWNIO_ARG: &str = "--install-pawnio";

/// Parse `--relaunch-from <pid>` from command-line arguments, if present.
pub fn parse_relaunch_from_arg() -> Option<u32> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == RELAUNCH_FROM_ARG {
            return args.next().and_then(|v| v.parse::<u32>().ok());
        }
        if let Some(rest) = arg.strip_prefix(&format!("{RELAUNCH_FROM_ARG}=")) {
            return rest.parse::<u32>().ok();
        }
    }
    None
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)] // same signatures as on Windows
mod unsupported {
    use std::path::Path;
    use std::time::Duration;

    use crate::error::{internal_key, Result};

    pub fn is_elevated() -> bool {
        false
    }

    pub fn wait_for_parent_exit(_pid: u32, _timeout: Duration) {}

    pub fn relaunch_as_admin() -> Result<()> {
        Err(internal_key(
            "errors.admin.relaunchFailed",
            "administrator elevation is only supported on Windows",
        ))
    }

    pub fn schtasks_exists() -> bool {
        false
    }

    pub fn schtasks_create(_exe: &Path) -> Result<()> {
        Ok(())
    }

    pub fn schtasks_delete() -> Result<()> {
        Ok(())
    }

    pub fn install_pawnio() -> Result<u32> {
        Err(internal_key(
            "errors.pawnio.installFailed",
            "PawnIO is only supported on Windows",
        ))
    }

    pub fn install_pawnio_headless() -> i32 {
        1
    }
}
