//! `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` on a dedicated thread with a Win32 message loop
//! (no polling).

use super::Helper;
use std::collections::BTreeMap;
use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;
use tokio::sync::mpsc;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, MAX_PATH};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    PostThreadMessageW, TranslateMessage, EVENT_SYSTEM_FOREGROUND, MSG, WINEVENT_OUTOFCONTEXT,
    WM_QUIT,
};

static HOOK_SENDER: std::sync::Mutex<Option<mpsc::UnboundedSender<Option<String>>>> =
    std::sync::Mutex::new(None);

pub(super) struct HookHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl HookHandle {
    pub(super) fn stop(mut self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn exe_from_hwnd(hwnd: HWND) -> Option<String> {
    if hwnd.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &raw mut pid);
    }
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; MAX_PATH as usize * 2];
    #[allow(clippy::cast_possible_truncation)]
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &raw mut len) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    let name = full.rsplit(['\\', '/']).next().unwrap_or(&full).trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let exe = exe_from_hwnd(hwnd);
    if let Ok(guard) = HOOK_SENDER.lock() {
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(exe);
        }
    }
}

pub(super) fn start_hook(sender: mpsc::UnboundedSender<Option<String>>) -> Option<HookHandle> {
    if let Ok(mut guard) = HOOK_SENDER.lock() {
        *guard = Some(sender.clone());
    }
    let (tid_tx, tid_rx) = std_mpsc::sync_channel::<u32>(1);
    let spawned = std::thread::Builder::new()
        .name("zerorgb-fg-hook".into())
        .spawn(move || {
            let tid = unsafe { GetCurrentThreadId() };
            let _ = tid_tx.send(tid);
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    std::ptr::null_mut(),
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if hook.is_null() {
                tracing::error!("SetWinEventHook(EVENT_SYSTEM_FOREGROUND) failed");
                return;
            }
            tracing::info!("auto-profile: foreground hook started");
            // Evaluate the current foreground window once on startup.
            let fg = unsafe { GetForegroundWindow() };
            let _ = sender.send(exe_from_hwnd(fg));

            let mut msg: MSG = unsafe { std::mem::zeroed() };
            loop {
                let ret = unsafe { GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) };
                if ret <= 0 {
                    break;
                }
                unsafe {
                    TranslateMessage(&raw const msg);
                    DispatchMessageW(&raw const msg);
                }
            }
            unsafe {
                UnhookWinEvent(hook);
            }
            tracing::info!("auto-profile: foreground hook stopped");
        });

    match spawned {
        Ok(join) => match tid_rx.recv() {
            Ok(thread_id) => Some(HookHandle {
                thread_id,
                join: Some(join),
            }),
            Err(_) => None,
        },
        Err(e) => {
            tracing::error!("failed to spawn foreground hook thread: {e}");
            None
        }
    }
}

pub(super) fn list_processes() -> Vec<String> {
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return vec![];
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    #[allow(clippy::cast_possible_truncation)]
    {
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    }
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut ok = unsafe { Process32FirstW(snap, &raw mut entry) };
    while ok != 0 {
        let nul = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..nul]);
        if name.to_ascii_lowercase().ends_with(".exe") {
            seen.entry(name.to_ascii_lowercase()).or_insert(name);
        }
        ok = unsafe { Process32NextW(snap, &raw mut entry) };
    }
    unsafe {
        CloseHandle(snap);
    }
    seen.into_values().collect()
}

#[allow(clippy::unused_async)] // Linux has to ask the desktop
pub(super) async fn helper() -> Helper {
    Helper::Unneeded
}

#[allow(clippy::unused_async, clippy::unnecessary_wraps)] // same signature as on Linux
pub(super) async fn install_helper() -> Result<Helper, String> {
    Ok(Helper::Unneeded)
}
