//! Kernel DRM display power state polling (`/sys/class/drm/card*-*/dpms`).

use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::watchers::DisplayPowerWatcher;

const POLL: Duration = Duration::from_secs(1);
const DRM_PATH: &str = "/sys/class/drm";

struct WatcherThread {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

/// Linux [`DisplayPowerWatcher`] that polls `/sys/class/drm/card*-*/dpms`.
#[derive(Default)]
pub struct SystemDisplayPowerWatcher {
    watcher: Mutex<Option<WatcherThread>>,
}

impl SystemDisplayPowerWatcher {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for SystemDisplayPowerWatcher {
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

impl DisplayPowerWatcher for SystemDisplayPowerWatcher {
    fn is_available(&self) -> bool {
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
                tracing::info!("display-off listener started (drm)");
                loop {
                    if let Some(off) = connectors_off(Path::new(DRM_PATH)) {
                        on_change(off);
                    }
                    if stopped.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
                        break;
                    }
                }
                tracing::info!("display-off listener stopped (drm)");
            });
        match spawned {
            Ok(thread) => *guard = Some(WatcherThread { stop, thread }),
            Err(e) => tracing::error!("failed to spawn display listener thread: {e}"),
        }
    }
}

/// Returns `true` when at least one connected DRM output exposes DPMS state.
pub fn drm_available() -> bool {
    connectors_off(Path::new(DRM_PATH)).is_some()
}

/// `None` when no display is connected, or the driver does not say.
pub fn connectors_off(drm: &Path) -> Option<bool> {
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
        let dir = tempfile::tempdir().unwrap();
        let drm = dir.path();
        let set = |name: &str, status: &str, dpms: &str| {
            let d = drm.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("status"), format!("{status}\n")).unwrap();
            std::fs::write(d.join("dpms"), format!("{dpms}\n")).unwrap();
        };
        assert_eq!(connectors_off(drm), None);
        std::fs::create_dir_all(drm.join("card1")).unwrap();
        set("card1-HDMI-A-1", "disconnected", "Off");
        assert_eq!(connectors_off(drm), None);
        // The closed lid of a laptop on an external monitor.
        set("card1-eDP-1", "connected", "Off");
        set("card0-DP-1", "connected", "On");
        assert_eq!(connectors_off(drm), Some(false));
        set("card0-DP-1", "connected", "Off");
        assert_eq!(connectors_off(drm), Some(true));
    }
}
