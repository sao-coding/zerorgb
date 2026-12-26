//! Linux desktop [`DisplayPowerWatcher`]: X11 DPMS in an X11 session, else kernel DRM connectors.

use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use x11rb::protocol::dpms::{ConnectionExt, DPMSMode};
use x11rb::rust_connection::RustConnection;
use zerorgb_service::power::linux::{connectors_off, drm_available};
use zerorgb_service::{DisplayPowerWatcher, SessionLockWatcher, SystemSessionLockWatcher};

#[derive(Default)]
pub struct DesktopSessionLockWatcher(SystemSessionLockWatcher);

impl SessionLockWatcher for DesktopSessionLockWatcher {
    fn is_available(&self) -> bool {
        self.0.is_available()
    }

    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>) {
        self.0.set_enabled(enabled, on_change);
    }
}

const POLL: Duration = Duration::from_secs(1);

struct WatcherThread {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

/// Desktop Linux [`DisplayPowerWatcher`] checking X11 DPMS first, then `/sys/class/drm`.
#[derive(Default)]
pub struct DesktopDisplayPowerWatcher {
    watcher: Mutex<Option<WatcherThread>>,
}

impl Drop for DesktopDisplayPowerWatcher {
    fn drop(&mut self) {
        if let Some(WatcherThread { stop, thread }) = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            drop(stop);
            let _ = thread.join();
        }
    }
}

impl DisplayPowerWatcher for DesktopDisplayPowerWatcher {
    fn is_available(&self) -> bool {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            if let Ok((conn, _)) = x11rb::connect(None) {
                if dpms_off(&conn).is_some() {
                    return true;
                }
            }
        }
        drm_available()
    }

    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>) {
        let mut guard = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(WatcherThread { stop, thread }) = guard.take() {
            drop(stop);
            let _ = thread.join();
        }
        if !enabled {
            return;
        }
        let (stop, stopped) = channel::<()>();
        let spawned = std::thread::Builder::new()
            .name("zerorgb-display".into())
            .spawn(move || {
                tracing::info!("display-off listener started");
                let mut source = Source::new();
                loop {
                    if let Some(off) = source.display_off() {
                        on_change(off);
                    }
                    if stopped.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
                        break;
                    }
                }
                tracing::info!("display-off listener stopped");
            });
        match spawned {
            Ok(thread) => *guard = Some(WatcherThread { stop, thread }),
            Err(e) => tracing::error!("failed to spawn display listener thread: {e}"),
        }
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
