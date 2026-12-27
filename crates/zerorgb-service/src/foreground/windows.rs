//! `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` on the shared hidden top-level
//! [`crate::window::MessageWindow`] thread (no extra thread, no polling).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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
    GetForegroundWindow, GetWindowThreadProcessId, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
};

use super::Helper;
use crate::window::MessageWindow;

static NEXT_HOOK_ID: AtomicU64 = AtomicU64::new(1);
static HOOK_SENDERS: Mutex<BTreeMap<u64, mpsc::UnboundedSender<Option<String>>>> =
    Mutex::new(BTreeMap::new());

pub(super) struct HookHandle {
    win: Arc<MessageWindow>,
    hook: isize,
    hook_id: u64,
    #[allow(dead_code)]
    registered_tid: u32,
}

impl HookHandle {
    fn unhook(&mut self) {
        let hook = std::mem::replace(&mut self.hook, 0);
        if hook == 0 {
            return;
        }
        if let Ok(mut guard) = HOOK_SENDERS.lock() {
            guard.remove(&self.hook_id);
        }
        let _ = self.win.run_on_thread(move |_| {
            unsafe {
                UnhookWinEvent(hook as HWINEVENTHOOK);
            }
            tracing::info!("auto-profile: foreground hook stopped");
        });
    }

    pub(super) fn stop(mut self) {
        self.unhook();
    }
}

impl Drop for HookHandle {
    fn drop(&mut self) {
        self.unhook();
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
    let senders: Vec<_> = HOOK_SENDERS
        .lock()
        .ok()
        .map(|guard| guard.values().cloned().collect())
        .unwrap_or_default();
    for tx in senders {
        let _ = tx.send(exe.clone());
    }
}

pub(super) fn start_hook(sender: mpsc::UnboundedSender<Option<String>>) -> Option<HookHandle> {
    let win = MessageWindow::acquire()?;
    let hook_id = NEXT_HOOK_ID.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut guard) = HOOK_SENDERS.lock() {
        guard.insert(hook_id, sender.clone());
    }
    let res = win.run_on_thread(move |_| {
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
            return None;
        }
        tracing::info!("auto-profile: foreground hook started");
        // Evaluate the current foreground window once on startup.
        let fg = unsafe { GetForegroundWindow() };
        let _ = sender.send(exe_from_hwnd(fg));
        Some((hook as isize, unsafe { GetCurrentThreadId() }))
    });
    if let Some(Some((hook, registered_tid))) = res {
        Some(HookHandle {
            win,
            hook,
            hook_id,
            registered_tid,
        })
    } else {
        if let Ok(mut guard) = HOOK_SENDERS.lock() {
            guard.remove(&hook_id);
        }
        None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_hook_registers_on_shared_message_window_thread() {
        let win = MessageWindow::acquire().expect("shared message window");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let handle = start_hook(tx).expect("foreground hook starts");

        assert_eq!(handle.registered_tid, win.thread_id());
        assert_ne!(handle.hook, 0);
        assert!(
            rx.try_recv().is_ok(),
            "startup should emit initial foreground exe"
        );

        handle.stop();
        assert!(rx.is_closed());
    }
}
