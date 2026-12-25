//! Whether the display is powered.
//!
//! No desktop-neutral signal exists, so this looks once a second while the option is on: at the
//! DPMS state of the X server in an X11 session, else at the kernel's connector states, which
//! every Wayland compositor changes when it blanks the screen.

use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use x11rb::protocol::dpms::{ConnectionExt, DPMSMode};
use x11rb::rust_connection::RustConnection;
use zerorgb_runtime::Runtime;

use super::super::lighting;

const POLL: Duration = Duration::from_secs(1);

/// Dropping the sender ends the watching thread.
struct Watcher {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}
static WATCHER: Mutex<Option<Watcher>> = Mutex::new(None);

pub(super) fn set_enabled(rt: &Arc<Runtime>, enabled: bool) {
    let mut watcher = WATCHER.lock().unwrap_or_else(PoisonError::into_inner);
    if !enabled {
        // Waits for the thread, so that its `lighting::forget` cannot come after a new one starts.
        if let Some(Watcher { stop, thread }) = watcher.take() {
            drop(stop);
            let _ = thread.join();
        }
        return;
    }
    if watcher.is_some() {
        return;
    }
    let (stop, stopped) = channel::<()>();
    let rt = Arc::clone(rt);
    let spawned = std::thread::Builder::new()
        .name("zerorgb-display".into())
        .spawn(move || {
            tracing::info!("display-off listener started");
            let mut source = Source::new();
            loop {
                match source.display_off() {
                    Some(true) => lighting::display_off(&rt),
                    Some(false) => lighting::display_on(&rt),
                    None => {}
                }
                if stopped.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
            lighting::forget();
            tracing::info!("display-off listener stopped");
        });
    match spawned {
        Ok(thread) => *watcher = Some(Watcher { stop, thread }),
        Err(e) => tracing::error!("failed to spawn display listener thread: {e}"),
    }
}

enum Source {
    X11(Box<RustConnection>),
    Kernel,
}

impl Source {
    fn new() -> Self {
        // XWayland answers DPMS requests too, but its state means nothing.
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Self::Kernel;
        }
        match x11rb::connect(None) {
            Ok((conn, _)) if dpms_off(&conn).is_some() => Self::X11(Box::new(conn)),
            _ => Self::Kernel,
        }
    }

    fn display_off(&mut self) -> Option<bool> {
        if let Self::X11(conn) = self {
            if let Some(off) = dpms_off(conn) {
                return Some(off);
            }
            *self = Self::Kernel;
        }
        connectors_off(Path::new("/sys/class/drm"))
    }
}

fn dpms_off(conn: &RustConnection) -> Option<bool> {
    let info = conn.dpms_info().ok()?.reply().ok()?;
    Some(info.state && info.power_level != DPMSMode::ON)
}

/// `None` when no display is connected, or the driver does not say.
fn connectors_off(drm: &Path) -> Option<bool> {
    let mut off = None;
    for connector in std::fs::read_dir(drm).ok()?.flatten() {
        let read = |file| {
            std::fs::read_to_string(connector.path().join(file)).map(|s| s.trim().to_owned())
        };
        if !matches!(read("status").as_deref(), Ok("connected")) {
            continue;
        }
        match read("dpms").as_deref() {
            Ok("On") => return Some(false),
            Ok(_) => off = Some(true),
            Err(_) => {}
        }
    }
    off
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_off_when_every_connected_output_is() {
        let drm = std::env::temp_dir().join(format!("zerorgb-drm-{}", std::process::id()));
        let set = |name: &str, status: &str, dpms: &str| {
            let dir = drm.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("status"), format!("{status}\n")).unwrap();
            std::fs::write(dir.join("dpms"), format!("{dpms}\n")).unwrap();
        };
        assert_eq!(connectors_off(&drm), None);
        std::fs::create_dir_all(drm.join("card1")).unwrap();
        set("card1-HDMI-A-1", "disconnected", "Off");
        assert_eq!(connectors_off(&drm), None);
        // The closed lid of a laptop on an external monitor.
        set("card1-eDP-1", "connected", "Off");
        set("card0-DP-1", "connected", "On");
        assert_eq!(connectors_off(&drm), Some(false));
        set("card0-DP-1", "connected", "Off");
        assert_eq!(connectors_off(&drm), Some(true));
        let _ = std::fs::remove_dir_all(drm);
    }
}
