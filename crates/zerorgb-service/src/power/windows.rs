//! Windows sleep/resume (`WM_POWERBROADCAST`), display power watcher
//! (`GUID_CONSOLE_DISPLAY_STATE`), and session lock watcher (`WM_WTSSESSION_CHANGE`),
//! multiplexed onto the shared hidden top-level `WS_POPUP` [`crate::window::MessageWindow`].

#![allow(clippy::upper_case_acronyms)]

use std::sync::{Arc, Mutex, PoisonError};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
    POWERBROADCAST_SETTING,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, SM_CMONITORS,
    WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use zerorgb_runtime::Runtime;

use crate::watchers::{DisplayPowerWatcher, SessionLockWatcher};
use crate::window::{HandlerGuard, MessageWindow, WtsSessionGuard};

const DEVICE_NOTIFY_WINDOW_HANDLE: u32 = 0x0000_0000;

/// `{6FE69556-704A-47A0-8F24-C28D936FDA47}` (`GUID_CONSOLE_DISPLAY_STATE`).
const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID {
    data1: 0x6FE6_9556,
    data2: 0x704A,
    data3: 0x47A0,
    data4: [0x8F, 0x24, 0xC2, 0x8D, 0x93, 0x6F, 0xDA, 0x47],
};

const DISPLAY_STATE_OFF: u32 = 0;
const DISPLAY_STATE_ON: u32 = 1;
const DISPLAY_STATE_DIMMED: u32 = 2;

fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

// ---- Sleep / resume listener ----

pub(super) struct SleepListenerGuard {
    _handler: Option<HandlerGuard>,
}

pub(super) fn spawn_sleep_listener(rt: Arc<Runtime>) -> SleepListenerGuard {
    let Some(win) = MessageWindow::acquire() else {
        return SleepListenerGuard { _handler: None };
    };
    let handler = win.register_handler(Arc::new(move |_hwnd, msg, wparam, _lparam| {
        if msg == WM_POWERBROADCAST {
            match wparam as u32 {
                PBT_APMSUSPEND => {
                    tracing::info!("system suspending: releasing device handles");
                    rt.suspend();
                    return Some(1);
                }
                PBT_APMRESUMEAUTOMATIC => {
                    tracing::info!("system resumed: rescanning devices");
                    rt.resume();
                    return Some(1);
                }
                _ => {}
            }
        }
        None
    }));
    SleepListenerGuard {
        _handler: Some(handler),
    }
}

// ---- Display power watcher (GUID_CONSOLE_DISPLAY_STATE) ----

type PowerCallback = Arc<dyn Fn(bool) + Send + Sync>;

struct DisplayWatchHandle {
    win: Arc<MessageWindow>,
    _handler: HandlerGuard,
    hpower: HPOWERNOTIFY,
}

impl Drop for DisplayWatchHandle {
    fn drop(&mut self) {
        let h = self.hpower;
        if h != 0 {
            self.win.post_to_thread(move |_| unsafe {
                UnregisterPowerSettingNotification(h);
                tracing::info!("display-off listener unregistered");
            });
        }
    }
}

/// Windows [`DisplayPowerWatcher`] listening for `GUID_CONSOLE_DISPLAY_STATE` on the shared
/// hidden top-level message window.
#[derive(Default)]
pub struct SystemDisplayPowerWatcher {
    watcher: Mutex<Option<DisplayWatchHandle>>,
}

impl SystemDisplayPowerWatcher {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for SystemDisplayPowerWatcher {
    fn drop(&mut self) {
        drop(
            self.watcher
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}

impl DisplayPowerWatcher for SystemDisplayPowerWatcher {
    fn is_available(&self) -> bool {
        unsafe { GetSystemMetrics(SM_CMONITORS) > 0 }
    }

    fn set_enabled(&self, enabled: bool, on_change: PowerCallback) {
        let mut guard = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        drop(guard.take());
        if !enabled {
            return;
        }
        let Some(win) = MessageWindow::acquire() else {
            return;
        };
        let handler = win.register_handler(Arc::new(move |_hwnd, msg, wparam, lparam| {
            if msg == WM_POWERBROADCAST && wparam as u32 == PBT_POWERSETTINGCHANGE && lparam != 0 {
                // SAFETY: Windows passes a valid pointer to POWERBROADCAST_SETTING for PBT_POWERSETTINGCHANGE.
                let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                if guid_eq(&setting.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE)
                    && setting.DataLength >= 4
                {
                    let state =
                        unsafe { std::ptr::read_unaligned(setting.Data.as_ptr().cast::<u32>()) };
                    let off = match state {
                        DISPLAY_STATE_OFF => Some(true),
                        DISPLAY_STATE_ON | DISPLAY_STATE_DIMMED => Some(false),
                        _ => None,
                    };
                    if let Some(off) = off {
                        on_change(off);
                    }
                    return Some(1);
                }
            }
            None
        }));
        let hpower = win
            .run_on_thread(|hwnd| {
                let guid = GUID_CONSOLE_DISPLAY_STATE;
                let h = unsafe {
                    RegisterPowerSettingNotification(
                        hwnd,
                        &raw const guid,
                        DEVICE_NOTIFY_WINDOW_HANDLE,
                    )
                };
                if h == 0 {
                    let err = unsafe { GetLastError() };
                    tracing::error!(
                        "RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE) failed: os error {err}"
                    );
                } else {
                    tracing::info!("display-off listener registered");
                }
                h
            })
            .unwrap_or(0);

        *guard = Some(DisplayWatchHandle {
            win,
            _handler: handler,
            hpower,
        });
    }
}

// ---- Session lock watcher (WTSRegisterSessionNotification) ----

struct LockWatchHandle {
    _handler: HandlerGuard,
    _wts: WtsSessionGuard,
}

/// Windows [`SessionLockWatcher`] listening for `WM_WTSSESSION_CHANGE` on the shared hidden
/// top-level message window.
#[derive(Default)]
pub struct SystemSessionLockWatcher {
    watcher: Mutex<Option<LockWatchHandle>>,
}

impl SystemSessionLockWatcher {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for SystemSessionLockWatcher {
    fn drop(&mut self) {
        drop(
            self.watcher
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }
}

impl SessionLockWatcher for SystemSessionLockWatcher {
    fn is_available(&self) -> bool {
        true
    }

    fn set_enabled(&self, enabled: bool, on_change: PowerCallback) {
        let mut guard = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        drop(guard.take());
        if !enabled {
            return;
        }
        let Some(win) = MessageWindow::acquire() else {
            return;
        };
        let handler = win.register_handler(Arc::new(move |_hwnd, msg, wparam, _lparam| {
            if msg == WM_WTSSESSION_CHANGE {
                let locked = match wparam as u32 {
                    WTS_SESSION_LOCK => Some(true),
                    WTS_SESSION_UNLOCK => Some(false),
                    _ => None,
                };
                if let Some(locked) = locked {
                    on_change(locked);
                }
                return Some(0);
            }
            None
        }));
        let wts = win.acquire_wts_session();
        *guard = Some(LockWatchHandle {
            _handler: handler,
            _wts: wts,
        });
    }
}

#[cfg(feature = "desktop")]
pub type DesktopDisplayPowerWatcher = SystemDisplayPowerWatcher;

#[cfg(feature = "desktop")]
pub type DesktopSessionLockWatcher = SystemSessionLockWatcher;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    #[test]
    fn shared_window_routes_display_power_and_session_lock_messages() {
        let win = MessageWindow::acquire().expect("shared window");

        let display_watcher = SystemDisplayPowerWatcher::new();
        let display_off = Arc::new(AtomicBool::new(false));
        let display_off_cb = Arc::clone(&display_off);
        display_watcher.set_enabled(
            true,
            Arc::new(move |off| {
                display_off_cb.store(off, Ordering::SeqCst);
            }),
        );

        let lock_watcher = SystemSessionLockWatcher::new();
        let locked = Arc::new(AtomicBool::new(false));
        let locked_cb = Arc::clone(&locked);
        lock_watcher.set_enabled(
            true,
            Arc::new(move |is_locked| {
                locked_cb.store(is_locked, Ordering::SeqCst);
            }),
        );

        // Simulated POWERBROADCAST_SETTING with 4-byte DWORD payload for GUID_CONSOLE_DISPLAY_STATE.
        #[repr(C)]
        struct DisplaySetting {
            guid: GUID,
            len: u32,
            data: u32,
        }
        let off_setting = DisplaySetting {
            guid: GUID_CONSOLE_DISPLAY_STATE,
            len: 4,
            data: DISPLAY_STATE_OFF,
        };
        let res = unsafe {
            SendMessageW(
                win.hwnd(),
                WM_POWERBROADCAST,
                PBT_POWERSETTINGCHANGE as usize,
                (&raw const off_setting) as isize,
            )
        };
        assert_eq!(res, 1);
        assert!(display_off.load(Ordering::SeqCst));

        let on_setting = DisplaySetting {
            guid: GUID_CONSOLE_DISPLAY_STATE,
            len: 4,
            data: DISPLAY_STATE_ON,
        };
        unsafe {
            SendMessageW(
                win.hwnd(),
                WM_POWERBROADCAST,
                PBT_POWERSETTINGCHANGE as usize,
                (&raw const on_setting) as isize,
            );
        }
        assert!(!display_off.load(Ordering::SeqCst));

        unsafe {
            SendMessageW(
                win.hwnd(),
                WM_WTSSESSION_CHANGE,
                WTS_SESSION_LOCK as usize,
                0,
            );
        }
        assert!(locked.load(Ordering::SeqCst));
        unsafe {
            SendMessageW(
                win.hwnd(),
                WM_WTSSESSION_CHANGE,
                WTS_SESSION_UNLOCK as usize,
                0,
            );
        }
        assert!(!locked.load(Ordering::SeqCst));

        display_watcher.set_enabled(false, Arc::new(|_| {}));
        lock_watcher.set_enabled(false, Arc::new(|_| {}));
    }
}
