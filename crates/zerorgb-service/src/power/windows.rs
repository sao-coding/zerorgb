//! Windows sleep/resume (`WM_POWERBROADCAST`) and display power watcher
//! (`GUID_CONSOLE_DISPLAY_STATE`).
//!
//! `WM_POWERBROADCAST` is only broadcast to top-level windows (`hwndParent == 0`), never to
//! message-only windows (`HWND_MESSAGE`). Both listeners spawn a dedicated thread owning a hidden
//! 0x0 top-level popup window (`WS_POPUP` with `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`).

#![allow(clippy::upper_case_acronyms)]

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
    POWERBROADCAST_SETTING,
};
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, PostMessageW, PostQuitMessage, RegisterClassExW, TranslateMessage, MSG,
    PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, SM_CMONITORS, WM_CLOSE,
    WM_DESTROY, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use zerorgb_runtime::Runtime;

use crate::watchers::{DisplayPowerWatcher, SessionLockWatcher};

const DEVICE_NOTIFY_WINDOW_HANDLE: u32 = 0x0000_0000;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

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

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn register_hidden_class(
    class_name: &[u16],
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> bool {
    let h_instance = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: h_instance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: null_mut(),
    };
    if unsafe { RegisterClassExW(&raw const wc) } == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            tracing::error!("RegisterClassExW for power listener failed: os error {err}");
            return false;
        }
    }
    true
}

fn create_hidden_window(class_name: &[u16]) -> HWND {
    let h_instance = unsafe { GetModuleHandleW(null()) };
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            h_instance,
            null_mut(),
        )
    }
}

fn pump_messages() {
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let ret = unsafe { GetMessageW(&raw mut msg, null_mut(), 0, 0) };
        if ret <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
}

// ---- Sleep / resume listener ----

thread_local! {
    static SLEEP_RUNTIME: RefCell<Option<Arc<Runtime>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn sleep_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_POWERBROADCAST {
        match wparam as u32 {
            PBT_APMSUSPEND => {
                tracing::info!("system suspending: releasing device handles");
                SLEEP_RUNTIME.with(|cell| {
                    if let Some(rt) = cell.borrow().as_ref() {
                        rt.suspend();
                    }
                });
                return 1;
            }
            PBT_APMRESUMEAUTOMATIC => {
                tracing::info!("system resumed: rescanning devices");
                SLEEP_RUNTIME.with(|cell| {
                    if let Some(rt) = cell.borrow().as_ref() {
                        rt.resume();
                    }
                });
                return 1;
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

pub(super) fn spawn_sleep_listener(rt: Arc<Runtime>) {
    let spawned = std::thread::Builder::new()
        .name("zerorgb-power".into())
        .spawn(move || {
            SLEEP_RUNTIME.with(|cell| *cell.borrow_mut() = Some(rt));
            let class_name = encode_wide("ZeroRgbSleepListener");
            if !register_hidden_class(&class_name, sleep_wnd_proc) {
                return;
            }
            let hwnd = create_hidden_window(&class_name);
            if hwnd.is_null() {
                let err = unsafe { GetLastError() };
                tracing::error!("CreateWindowExW for sleep listener failed: os error {err}");
                return;
            }
            pump_messages();
            SLEEP_RUNTIME.with(|cell| *cell.borrow_mut() = None);
        });
    if let Err(e) = spawned {
        tracing::error!("failed to spawn power listener thread: {e}");
    }
}

// ---- Display power watcher (GUID_CONSOLE_DISPLAY_STATE) ----

type DisplayCallback = Arc<dyn Fn(bool) + Send + Sync>;

thread_local! {
    static DISPLAY_CB: RefCell<Option<DisplayCallback>> = const { RefCell::new(None) };
    static DISPLAY_NOTIFY: RefCell<HPOWERNOTIFY> = const { RefCell::new(0) };
}

unsafe extern "system" fn display_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_DESTROY => {
            DISPLAY_NOTIFY.with(|cell| {
                let h = std::mem::replace(&mut *cell.borrow_mut(), 0);
                if h != 0 {
                    unsafe {
                        UnregisterPowerSettingNotification(h);
                    }
                }
            });
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        WM_POWERBROADCAST if wparam as u32 == PBT_POWERSETTINGCHANGE && lparam != 0 => {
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
                    DISPLAY_CB.with(|cell| {
                        if let Some(cb) = cell.borrow().as_ref() {
                            cb(off);
                        }
                    });
                }
                return 1;
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct WatcherThread {
    hwnd: isize,
    join: Option<JoinHandle<()>>,
}

impl WatcherThread {
    fn stop(mut self) {
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Windows [`DisplayPowerWatcher`] listening for `GUID_CONSOLE_DISPLAY_STATE` via a hidden window.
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
        if let Some(w) = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            w.stop();
        }
    }
}

impl DisplayPowerWatcher for SystemDisplayPowerWatcher {
    fn is_available(&self) -> bool {
        unsafe { GetSystemMetrics(SM_CMONITORS) > 0 }
    }

    fn set_enabled(&self, enabled: bool, on_change: DisplayCallback) {
        let mut guard = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(prev) = guard.take() {
            prev.stop();
        }
        if !enabled {
            return;
        }
        let (tx, rx) = std_mpsc::sync_channel::<isize>(1);
        let spawned = std::thread::Builder::new()
            .name("zerorgb-display-power".into())
            .spawn(move || {
                DISPLAY_CB.with(|cell| *cell.borrow_mut() = Some(on_change));
                let class_name = encode_wide("ZeroRgbDisplayPowerListener");
                if !register_hidden_class(&class_name, display_wnd_proc) {
                    let _ = tx.send(0);
                    return;
                }
                let hwnd = create_hidden_window(&class_name);
                if hwnd.is_null() {
                    let err = unsafe { GetLastError() };
                    tracing::error!(
                        "CreateWindowExW for display power listener failed: os error {err}"
                    );
                    let _ = tx.send(0);
                    return;
                }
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
                    DISPLAY_NOTIFY.with(|cell| *cell.borrow_mut() = h);
                    tracing::info!("display-off listener registered");
                }
                let _ = tx.send(hwnd as isize);
                pump_messages();
                DISPLAY_CB.with(|cell| *cell.borrow_mut() = None);
                tracing::info!("display-off listener unregistered");
            });
        match spawned {
            Ok(join) => {
                if let Ok(hwnd) = rx.recv() {
                    if hwnd != 0 {
                        *guard = Some(WatcherThread {
                            hwnd,
                            join: Some(join),
                        });
                    } else {
                        let _ = join.join();
                    }
                }
            }
            Err(e) => tracing::error!("failed to spawn display power listener thread: {e}"),
        }
    }
}

// ---- Session lock watcher (WTSRegisterSessionNotification) ----

thread_local! {
    static LOCK_CB: RefCell<Option<DisplayCallback>> = const { RefCell::new(None) };
    static LOCK_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

unsafe extern "system" fn lock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_DESTROY => {
            LOCK_REGISTERED.with(|cell| {
                if std::mem::replace(&mut *cell.borrow_mut(), false) {
                    unsafe {
                        WTSUnRegisterSessionNotification(hwnd);
                    }
                }
            });
            unsafe {
                PostQuitMessage(0);
            }
            return 0;
        }
        WM_WTSSESSION_CHANGE => {
            let locked = match wparam as u32 {
                WTS_SESSION_LOCK => Some(true),
                WTS_SESSION_UNLOCK => Some(false),
                _ => None,
            };
            if let Some(locked) = locked {
                LOCK_CB.with(|cell| {
                    if let Some(cb) = cell.borrow().as_ref() {
                        cb(locked);
                    }
                });
            }
            return 0;
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Windows [`SessionLockWatcher`] listening for `WM_WTSSESSION_CHANGE` via a hidden window.
#[derive(Default)]
pub struct SystemSessionLockWatcher {
    watcher: Mutex<Option<WatcherThread>>,
}

impl SystemSessionLockWatcher {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for SystemSessionLockWatcher {
    fn drop(&mut self) {
        if let Some(w) = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            w.stop();
        }
    }
}

impl SessionLockWatcher for SystemSessionLockWatcher {
    fn is_available(&self) -> bool {
        true
    }

    fn set_enabled(&self, enabled: bool, on_change: DisplayCallback) {
        let mut guard = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(prev) = guard.take() {
            prev.stop();
        }
        if !enabled {
            return;
        }
        let (tx, rx) = std_mpsc::sync_channel::<isize>(1);
        let spawned = std::thread::Builder::new()
            .name("zerorgb-session-lock".into())
            .spawn(move || {
                LOCK_CB.with(|cell| *cell.borrow_mut() = Some(on_change));
                let class_name = encode_wide("ZeroRgbSessionLockListener");
                if !register_hidden_class(&class_name, lock_wnd_proc) {
                    let _ = tx.send(0);
                    return;
                }
                let hwnd = create_hidden_window(&class_name);
                if hwnd.is_null() {
                    let err = unsafe { GetLastError() };
                    tracing::error!(
                        "CreateWindowExW for session lock listener failed: os error {err}"
                    );
                    let _ = tx.send(0);
                    return;
                }
                if unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } == 0 {
                    let err = unsafe { GetLastError() };
                    tracing::error!("WTSRegisterSessionNotification failed: os error {err}");
                } else {
                    LOCK_REGISTERED.with(|cell| *cell.borrow_mut() = true);
                    tracing::info!("session-lock listener registered");
                }
                let _ = tx.send(hwnd as isize);
                pump_messages();
                LOCK_CB.with(|cell| *cell.borrow_mut() = None);
                tracing::info!("session-lock listener unregistered");
            });
        match spawned {
            Ok(join) => {
                if let Ok(hwnd) = rx.recv() {
                    if hwnd != 0 {
                        *guard = Some(WatcherThread {
                            hwnd,
                            join: Some(join),
                        });
                    } else {
                        let _ = join.join();
                    }
                }
            }
            Err(e) => tracing::error!("failed to spawn session lock listener thread: {e}"),
        }
    }
}
