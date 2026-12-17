//! System sleep/resume and console display state listener.
//!
//! On Windows, `WM_POWERBROADCAST` is only broadcast to top-level windows (`hwndParent == 0`),
//! never to message-only windows (`HWND_MESSAGE`). We spawn a dedicated background thread owning
//! a hidden 0x0 top-level popup window (`WS_POPUP` with `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`,
//! never shown) so power notifications keep arriving even when the Tauri WebView2 window is
//! destroyed while minimized to the system tray.

use std::sync::Arc;
use zerorgb_runtime::Runtime;

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms)]
mod win {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Power::{
        RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
        POWERBROADCAST_SETTING,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
    use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
    use zerorgb_core::device::DeviceId;
    use zerorgb_core::lighting::LightingMode;
    use zerorgb_runtime::Runtime;

    type HWND = *mut c_void;
    type HINSTANCE = *mut c_void;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;
    type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;

    const WS_POPUP: u32 = 0x8000_0000;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

    const WM_POWERBROADCAST: u32 = 0x0218;
    const PBT_APMSUSPEND: usize = 0x0004;
    const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
    const PBT_POWERSETTINGCHANGE: usize = 0x8013;

    const WM_APP_SYNC_DISPLAY_NOTIFY: u32 = 0x8001;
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

    #[repr(C)]
    #[allow(clippy::upper_case_acronyms)]
    struct WNDCLASSEXW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: WNDPROC,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: HINSTANCE,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[repr(C)]
    #[allow(clippy::upper_case_acronyms)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[allow(clippy::upper_case_acronyms)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        w_param: WPARAM,
        l_param: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> HINSTANCE;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: HWND,
            h_menu: *mut c_void,
            h_instance: HINSTANCE,
            lp_param: *mut c_void,
        ) -> HWND;
        fn DefWindowProcW(h_wnd: HWND, msg: u32, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
        fn GetMessageW(
            lp_msg: *mut MSG,
            h_wnd: HWND,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const MSG) -> i32;
        fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
    }

    static RUNTIME: OnceLock<Arc<Runtime>> = OnceLock::new();
    static POWER_HWND: OnceLock<isize> = OnceLock::new();
    static DISPLAY_OFF_ENABLED: AtomicBool = AtomicBool::new(false);
    static DISPLAY_NOTIFY_HANDLE: Mutex<isize> = Mutex::new(0);
    static SAVED_LIGHTING: Mutex<Option<Vec<(DeviceId, String, LightingMode)>>> = Mutex::new(None);

    fn guid_eq(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    fn sync_display_notify(hwnd: HWND, enable: bool) {
        let mut guard = DISPLAY_NOTIFY_HANDLE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if enable {
            if *guard == 0 {
                let guid = GUID_CONSOLE_DISPLAY_STATE;
                let h: HPOWERNOTIFY = unsafe {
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
                    *guard = h;
                    tracing::info!("display-off listener registered");
                }
            }
        } else if *guard != 0 {
            let h: HPOWERNOTIFY = *guard;
            *guard = 0;
            unsafe {
                UnregisterPowerSettingNotification(h);
            }
            if let Ok(mut saved) = SAVED_LIGHTING.lock() {
                *saved = None;
            }
            tracing::info!("display-off listener unregistered");
        }
    }

    fn handle_display_off(rt: &Runtime) {
        let mut saved = SAVED_LIGHTING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if saved.is_some() {
            return;
        }
        let Ok(Response::Devices(devs)) = rt.query(Query::Devices) else {
            return;
        };
        let mut snapshot = Vec::new();
        for d in devs {
            for (zone, st) in d.lighting {
                snapshot.push((d.info.id.clone(), zone, st.mode));
            }
        }
        let count = snapshot.len();
        *saved = Some(snapshot);
        drop(saved);

        if let Err(e) = rt.execute(
            Command::SetLighting {
                target: Target::All,
                mode: LightingMode::Off,
                ttl_secs: None,
            },
            Origin::Ui,
        ) {
            tracing::warn!("display off: failed to turn off lighting: {e}");
        } else {
            tracing::info!("display off: turned off lighting ({count} zone(s))");
        }
    }

    fn handle_display_on(rt: &Runtime) {
        let snapshot = SAVED_LIGHTING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(snapshot) = snapshot else {
            return;
        };
        let count = snapshot.len();
        for (device, zone, mode) in snapshot {
            if let Err(e) = rt.execute(
                Command::SetLighting {
                    target: Target::Zone { device, zone },
                    mode,
                    ttl_secs: None,
                },
                Origin::Ui,
            ) {
                tracing::warn!("display on: failed to restore zone lighting: {e}");
            }
        }
        tracing::info!("display on: restored lighting ({count} zone(s))");
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_APP_SYNC_DISPLAY_NOTIFY {
            sync_display_notify(hwnd, wparam != 0);
            return 0;
        }
        if msg == WM_POWERBROADCAST {
            match wparam {
                PBT_APMSUSPEND => {
                    tracing::info!("system suspending: releasing device handles");
                    if let Some(rt) = RUNTIME.get() {
                        rt.suspend();
                    }
                    return 1;
                }
                PBT_APMRESUMEAUTOMATIC => {
                    tracing::info!("system resumed: rescanning devices");
                    if let Some(rt) = RUNTIME.get() {
                        rt.resume();
                    }
                    return 1;
                }
                PBT_POWERSETTINGCHANGE if lparam != 0 => {
                    // SAFETY: Windows passes a valid pointer to POWERBROADCAST_SETTING for PBT_POWERSETTINGCHANGE.
                    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                    if guid_eq(&setting.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE)
                        && setting.DataLength >= 4
                    {
                        let state = unsafe {
                            std::ptr::read_unaligned(setting.Data.as_ptr().cast::<u32>())
                        };
                        if let Some(rt) = RUNTIME.get() {
                            match state {
                                DISPLAY_STATE_OFF => handle_display_off(rt),
                                DISPLAY_STATE_ON | DISPLAY_STATE_DIMMED => handle_display_on(rt),
                                _ => {}
                            }
                        }
                        return 1;
                    }
                }
                _ => {}
            }
        }
        // SAFETY: forwarding the unmodified message to the default window procedure.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub(super) fn spawn(rt: Arc<Runtime>, off_on_display_sleep: bool) {
        DISPLAY_OFF_ENABLED.store(off_on_display_sleep, Ordering::SeqCst);
        if RUNTIME.set(rt).is_err() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("zerorgb-power".into())
            .spawn(run_loop);
        if let Err(e) = spawned {
            tracing::error!("failed to spawn power listener thread: {e}");
        }
    }

    pub(super) fn set_display_off_enabled(enabled: bool) {
        DISPLAY_OFF_ENABLED.store(enabled, Ordering::SeqCst);
        if let Some(&hwnd_raw) = POWER_HWND.get() {
            unsafe {
                PostMessageW(
                    hwnd_raw as HWND,
                    WM_APP_SYNC_DISPLAY_NOTIFY,
                    usize::from(enabled),
                    0,
                );
            }
        }
    }

    fn run_loop() {
        let class_name: Vec<u16> = "ZeroRgbPowerListener"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let h_instance = unsafe { GetModuleHandleW(null()) };
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon: null_mut(),
            h_cursor: null_mut(),
            hbr_background: null_mut(),
            lpsz_menu_name: null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: null_mut(),
        };
        if unsafe { RegisterClassExW(&raw const wc) } == 0 {
            let err = unsafe { GetLastError() };
            tracing::error!("RegisterClassExW for power listener failed: os error {err}");
            return;
        }
        // Top-level hidden window (hwndParent = 0, never ShowWindow): receives WM_POWERBROADCAST
        // without appearing in the taskbar or Alt+Tab switcher.
        let hwnd = unsafe {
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
        };
        if hwnd.is_null() {
            let err = unsafe { GetLastError() };
            tracing::error!("CreateWindowExW for power listener failed: os error {err}");
            return;
        }
        let _ = POWER_HWND.set(hwnd as isize);
        if DISPLAY_OFF_ENABLED.load(Ordering::SeqCst) {
            sync_display_notify(hwnd, true);
        }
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
        sync_display_notify(hwnd, false);
    }
}

pub fn spawn_power_listener(rt: Arc<Runtime>, off_on_display_sleep: bool) {
    #[cfg(windows)]
    win::spawn(rt, off_on_display_sleep);
    #[cfg(not(windows))]
    let _ = (rt, off_on_display_sleep);
}

pub fn set_display_off_enabled(enabled: bool) {
    #[cfg(windows)]
    win::set_display_off_enabled(enabled);
    #[cfg(not(windows))]
    let _ = enabled;
}
