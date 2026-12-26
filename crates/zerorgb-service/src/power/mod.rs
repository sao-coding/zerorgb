//! System sleep/resume and console display power management.

mod lighting;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use zerorgb_runtime::Runtime;

pub use self::lighting::DisplayPowerLighting;
pub use self::platform::SystemDisplayPowerWatcher;
use crate::watchers::DisplayPowerWatcher;

/// Coordinates OS sleep/resume handling and the "lights off when display turns off" policy.
pub struct PowerManager {
    lighting: Arc<DisplayPowerLighting>,
    watcher: Arc<dyn DisplayPowerWatcher>,
    enabled: Arc<AtomicBool>,
}

impl PowerManager {
    /// Start the OS sleep/resume listener and synchronize initial display-off watching.
    pub fn start(
        rt: Arc<Runtime>,
        watcher: Arc<dyn DisplayPowerWatcher>,
        off_on_display_sleep: bool,
    ) -> Arc<Self> {
        platform::spawn_sleep_listener(Arc::clone(&rt));
        let mgr = Arc::new(Self {
            lighting: Arc::new(DisplayPowerLighting::new(rt)),
            watcher,
            enabled: Arc::new(AtomicBool::new(false)),
        });
        mgr.set_display_off_enabled(off_on_display_sleep);
        mgr
    }

    pub fn is_display_watch_available(&self) -> bool {
        self.watcher.is_available()
    }

    /// Enable or disable turning lights off when the display sleeps.
    pub fn set_display_off_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if enabled {
            let lighting = Arc::clone(&self.lighting);
            let flag = Arc::clone(&self.enabled);
            let cb: Arc<dyn Fn(bool) + Send + Sync> = Arc::new(move |off| {
                if !flag.load(Ordering::Acquire) {
                    return;
                }
                if off {
                    lighting.display_off();
                } else {
                    lighting.display_on();
                }
            });
            self.watcher.set_enabled(true, cb);
        } else {
            self.watcher.set_enabled(false, Arc::new(|_| {}));
            self.lighting.forget();
        }
    }

    pub fn shutdown(&self) {
        self.set_display_off_enabled(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type DisplayCallback = Arc<dyn Fn(bool) + Send + Sync>;

    struct MockDisplayWatcher {
        available: bool,
        callback: Mutex<Option<DisplayCallback>>,
    }

    impl DisplayPowerWatcher for MockDisplayWatcher {
        fn is_available(&self) -> bool {
            self.available
        }

        fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>) {
            let mut guard = self.callback.lock().unwrap();
            if enabled {
                *guard = Some(on_change);
            } else {
                *guard = None;
            }
        }
    }

    #[test]
    fn power_manager_tracks_watcher_availability_and_toggles() {
        let dir = tempfile::tempdir().unwrap();
        let rt = Runtime::start_with(
            zerorgb_runtime::RuntimeConfig {
                plugin_dirs: vec![],
                state_path: dir.path().join("state.json"),
                enable_hidapi: false,
                enable_usb: false,
                enable_gpu_i2c: false,
                enable_smbus_ram: false,
                enable_serial: false,
                enable_virtual_demo: false,
                ..Default::default()
            },
            vec![],
            vec![],
            vec![],
            vec![],
        )
        .unwrap();

        let watcher = Arc::new(MockDisplayWatcher {
            available: false,
            callback: Mutex::new(None),
        });
        let mgr = PowerManager::start(
            Arc::clone(&rt),
            Arc::clone(&watcher) as Arc<dyn DisplayPowerWatcher>,
            false,
        );
        assert!(!mgr.is_display_watch_available());
        assert!(watcher.callback.lock().unwrap().is_none());

        mgr.set_display_off_enabled(true);
        assert!(watcher.callback.lock().unwrap().is_some());

        mgr.shutdown();
        assert!(watcher.callback.lock().unwrap().is_none());
        rt.shutdown();
    }
}
