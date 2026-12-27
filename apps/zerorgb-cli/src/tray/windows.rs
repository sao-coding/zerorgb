//! Raw Win32 system tray icon and popup menu on the shared hidden `WS_POPUP` window thread.

#![allow(clippy::upper_case_acronyms)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, PoisonError};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HWND, POINT};
use windows_sys::Win32::Security::{
    DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenElevation, TokenPrimary,
    TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::SystemServices::MAXIMUM_ALLOWED;
use windows_sys::Win32::System::Threading::{
    CreateProcessWithTokenW, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, ChangeWindowMessageFilterEx, CreateIconFromResourceEx,
    CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetShellWindow, GetSystemMetrics,
    GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    TrackPopupMenuEx, ASFW_ANY, HICON, HMENU, LR_DEFAULTCOLOR, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSGFLT_ALLOW, SM_CXSMICON, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_NULL,
};
use zerorgb_service::window::{HandlerGuard, MessageWindow};

use super::{TrayAction, TrayMenuItem, TrayMenuModel, TraySubmenuItem};

const APP_ICON_ICO: &[u8] = include_bytes!("../../../zerorgb/src-tauri/icons/icon.ico");
const WM_TRAY_CALLBACK: u32 = WM_APP + 42;
const TRAY_ICON_ID: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayCallback {
    Open,
    ContextMenu,
}

/// Maps `NOTIFYICON_VERSION_4` tray callback events to at most one UI action. Windows emits
/// both `WM_LBUTTONUP` and `NIN_SELECT` on a single left-click (and `WM_RBUTTONUP` + `WM_CONTEXTMENU`
/// on right-click), so handling only the canonical v4 notifications ensures one click = one action.
fn tray_callback_action(event: u32) -> Option<TrayCallback> {
    match event {
        x if x == NIN_SELECT || x == NIN_KEYSELECT => Some(TrayCallback::Open),
        x if x == WM_CONTEXTMENU => Some(TrayCallback::ContextMenu),
        _ => None,
    }
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn os_to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

struct OwnedIcon(isize);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                DestroyIcon(self.0 as HICON);
            }
        }
    }
}

fn hicon_from_ico_bytes(ico: &[u8], target_px: i32) -> Option<OwnedIcon> {
    if ico.len() < 6 {
        return None;
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return None;
    }

    let mut best_ge: Option<(i32, usize, usize)> = None;
    let mut best_lt: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let off = 6 + i * 16;
        let width = if ico[off] == 0 {
            256
        } else {
            i32::from(ico[off])
        };
        let bytes_in_res =
            u32::from_le_bytes([ico[off + 8], ico[off + 9], ico[off + 10], ico[off + 11]]) as usize;
        let img_off =
            u32::from_le_bytes([ico[off + 12], ico[off + 13], ico[off + 14], ico[off + 15]])
                as usize;
        if img_off
            .checked_add(bytes_in_res)
            .is_none_or(|end| end > ico.len())
        {
            continue;
        }
        if width >= target_px {
            if best_ge.is_none_or(|(w, _, _)| width < w) {
                best_ge = Some((width, img_off, bytes_in_res));
            }
        } else if best_lt.is_none_or(|(w, _, _)| width > w) {
            best_lt = Some((width, img_off, bytes_in_res));
        }
    }

    let (_, img_off, bytes_in_res) = best_ge.or(best_lt)?;
    let slice = &ico[img_off..img_off + bytes_in_res];
    let hicon = unsafe {
        CreateIconFromResourceEx(
            slice.as_ptr(),
            slice.len() as u32,
            1,
            0x0003_0000,
            target_px,
            target_px,
            LR_DEFAULTCOLOR,
        )
    };
    if hicon.is_null() {
        None
    } else {
        Some(OwnedIcon(hicon as isize))
    }
}

fn make_notify_icon_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = icon;
    nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    let tip = encode_wide("zerorgb");
    let copy_len = tip.len().min(nid.szTip.len());
    nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
    nid
}

fn add_tray_icon(hwnd: HWND, icon: HICON) -> bool {
    let nid = make_notify_icon_data(hwnd, icon);
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &raw const nid) } != 0;
    if added {
        unsafe {
            Shell_NotifyIconW(NIM_SETVERSION, &raw const nid);
        }
    }
    added
}

fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &raw const nid);
    }
}

fn build_hmenu(model: &TrayMenuModel) -> Option<(HMENU, Vec<(u32, TrayAction)>)> {
    let hmenu = unsafe { CreatePopupMenu() };
    if hmenu.is_null() {
        return None;
    }
    let mut next_id: u32 = 1;
    let mut actions = Vec::new();

    for item in &model.items {
        match item {
            TrayMenuItem::Action { label, action } => {
                let id = next_id;
                next_id += 1;
                let wide = encode_wide(label);
                unsafe {
                    AppendMenuW(hmenu, MF_STRING, id as usize, wide.as_ptr());
                }
                actions.push((id, action.clone()));
            }
            TrayMenuItem::Submenu { label, items } => {
                let sub = unsafe { CreatePopupMenu() };
                if sub.is_null() {
                    continue;
                }
                for sub_item in items {
                    match sub_item {
                        TraySubmenuItem::Profile {
                            id: profile_id,
                            label,
                            checked,
                        } => {
                            let cmd_id = next_id;
                            next_id += 1;
                            let wide = encode_wide(label);
                            let flags =
                                MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED };
                            unsafe {
                                AppendMenuW(sub, flags, cmd_id as usize, wide.as_ptr());
                            }
                            actions.push((cmd_id, TrayAction::ApplyProfile(profile_id.clone())));
                        }
                        TraySubmenuItem::Disabled { label } => {
                            let wide = encode_wide(label);
                            unsafe {
                                AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, wide.as_ptr());
                            }
                        }
                    }
                }
                let wide = encode_wide(label);
                unsafe {
                    AppendMenuW(hmenu, MF_POPUP, sub as usize, wide.as_ptr());
                }
            }
            TrayMenuItem::Separator => unsafe {
                AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
            },
        }
    }

    Some((hmenu, actions))
}

fn show_popup_menu(
    hwnd: HWND,
    model_lock: &Mutex<TrayMenuModel>,
    on_action: &Arc<dyn Fn(TrayAction) + Send + Sync>,
) {
    let model = model_lock
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some((hmenu, actions)) = build_hmenu(&model) else {
        return;
    };
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&raw mut pt);
        SetForegroundWindow(hwnd);
        AllowSetForegroundWindow(ASFW_ANY);
    }
    let cmd = unsafe {
        TrackPopupMenuEx(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            hwnd,
            null(),
        )
    };
    unsafe {
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(hmenu);
    }
    if cmd > 0 {
        let cmd_id = cmd as u32;
        if let Some((_, action)) = actions.into_iter().find(|(id, _)| *id == cmd_id) {
            on_action(action);
        }
    }
}

struct BackendInner {
    win: Arc<MessageWindow>,
    model: Arc<Mutex<TrayMenuModel>>,
    _handler: HandlerGuard,
    _icon: OwnedIcon,
}

impl Drop for BackendInner {
    fn drop(&mut self) {
        let _ = self.win.run_on_thread(|hwnd| {
            remove_tray_icon(hwnd);
        });
    }
}

#[derive(Clone)]
pub struct BackendHandle {
    inner: Arc<BackendInner>,
}

impl BackendHandle {
    #[allow(clippy::unused_async)]
    pub async fn update(&self, model: TrayMenuModel) {
        *self
            .inner
            .model
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = model;
    }

    #[allow(clippy::unused_async)]
    pub async fn shutdown(self) {
        drop(self);
    }
}

#[allow(clippy::unused_async)]
pub async fn start(
    initial: TrayMenuModel,
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
) -> Option<BackendHandle> {
    let win = MessageWindow::acquire()?;
    let target_px = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let icon = hicon_from_ico_bytes(APP_ICON_ICO, target_px)?;
    let icon_raw = icon.0;
    let model = Arc::new(Mutex::new(initial));
    let model_handler = Arc::clone(&model);
    let taskbar_msg_name = encode_wide("TaskbarCreated");
    let taskbar_created = unsafe { RegisterWindowMessageW(taskbar_msg_name.as_ptr()) };

    let handler = win.register_handler(Arc::new(move |hwnd, msg, _wparam, lparam| {
        if taskbar_created != 0 && msg == taskbar_created {
            if !add_tray_icon(hwnd, icon_raw as HICON) {
                tracing::warn!("tray: failed to re-add icon after TaskbarCreated");
            }
            return Some(0);
        }
        if msg == WM_TRAY_CALLBACK {
            let event = (lparam as usize & 0xFFFF) as u32;
            match tray_callback_action(event) {
                Some(TrayCallback::Open) => {
                    unsafe {
                        AllowSetForegroundWindow(ASFW_ANY);
                    }
                    on_action(TrayAction::OpenApp);
                    return Some(0);
                }
                Some(TrayCallback::ContextMenu) => {
                    show_popup_menu(hwnd, &model_handler, &on_action);
                    return Some(0);
                }
                None => {}
            }
        }
        if msg == WM_DESTROY {
            remove_tray_icon(hwnd);
        }
        None
    }));

    let added = win
        .run_on_thread(move |hwnd| {
            if taskbar_created != 0 {
                unsafe {
                    ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, null_mut());
                }
            }
            add_tray_icon(hwnd, icon_raw as HICON)
        })
        .unwrap_or(false);

    if !added {
        tracing::warn!("tray: Shell_NotifyIconW(NIM_ADD) failed");
    }

    Some(BackendHandle {
        inner: Arc::new(BackendInner {
            win,
            model,
            _handler: handler,
            _icon: icon,
        }),
    })
}

fn is_elevated() -> bool {
    let mut token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &raw mut ret_len,
        )
    };
    unsafe {
        CloseHandle(token);
    }
    ok != 0 && elevation.TokenIsElevated != 0
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn launch_de_elevated(app_exe: &Path) -> Result<(), String> {
    let shell_hwnd = unsafe { GetShellWindow() };
    if shell_hwnd.is_null() {
        return Err("explorer shell window is unavailable".into());
    }
    let mut shell_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(shell_hwnd, &raw mut shell_pid);
    }
    if shell_pid == 0 {
        return Err("cannot resolve explorer process id".into());
    }
    let shell_proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, shell_pid) };
    if shell_proc.is_null() {
        return Err(format!(
            "OpenProcess(explorer) failed: os error {}",
            unsafe { GetLastError() }
        ));
    }
    let _proc_guard = OwnedHandle(shell_proc);

    let mut shell_token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(shell_proc, TOKEN_DUPLICATE, &raw mut shell_token) } == 0 {
        return Err(format!(
            "OpenProcessToken(explorer) failed: os error {}",
            unsafe { GetLastError() }
        ));
    }
    let _shell_tok_guard = OwnedHandle(shell_token);

    let mut primary_token: HANDLE = null_mut();
    if unsafe {
        DuplicateTokenEx(
            shell_token,
            MAXIMUM_ALLOWED,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &raw mut primary_token,
        )
    } == 0
    {
        return Err(format!("DuplicateTokenEx failed: os error {}", unsafe {
            GetLastError()
        }));
    }
    let _primary_guard = OwnedHandle(primary_token);

    let exe_w = os_to_wide(app_exe.as_os_str());
    let mut cmd_w = encode_wide(&format!("\"{}\"", app_exe.display()));
    let cwd_w = app_exe.parent().map(|p| os_to_wide(p.as_os_str()));
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let ok = unsafe {
        CreateProcessWithTokenW(
            primary_token,
            0,
            exe_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            0,
            null(),
            cwd_w.as_ref().map_or(null(), Vec::as_ptr),
            &raw const si,
            &raw mut pi,
        )
    };
    if ok == 0 {
        return Err(format!(
            "CreateProcessWithTokenW failed: os error {}",
            unsafe { GetLastError() }
        ));
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

fn resolve_app_exe(current_exe: Option<&Path>) -> Option<PathBuf> {
    current_exe
        .and_then(Path::parent)
        .map(|dir| dir.join("zerorgb-app.exe"))
}

pub fn launch_app() {
    let exe = std::env::current_exe().ok();
    let Some(app_exe) = resolve_app_exe(exe.as_deref()) else {
        tracing::warn!("tray: cannot resolve daemon executable path");
        return;
    };
    if !app_exe.is_file() {
        tracing::warn!("tray: UI executable not found at {}", app_exe.display());
        return;
    }

    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }

    if is_elevated() {
        if let Err(e) = launch_de_elevated(&app_exe) {
            tracing::warn!("tray: de-elevated launch failed ({e}); falling back to normal spawn");
        } else {
            return;
        }
    }

    let mut cmd = std::process::Command::new(&app_exe);
    if let Some(dir) = app_exe.parent() {
        cmd.current_dir(dir);
    }
    if let Err(e) = cmd.spawn() {
        tracing::warn!("tray: failed to launch {}: {e}", app_exe.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_embedded_ico_into_hicon() {
        let icon = hicon_from_ico_bytes(APP_ICON_ICO, 16).expect("valid HICON from icon.ico");
        assert_ne!(icon.0, 0);
    }

    #[test]
    fn builds_native_win32_menu_with_profiles_submenu() {
        let model = TrayMenuModel::from_service_state(
            Some("en"),
            None,
            &[
                zerorgb_service::profiles::ProfileMeta {
                    id: "p1".into(),
                    name: "Work".into(),
                    updated_at: 1,
                },
                zerorgb_service::profiles::ProfileMeta {
                    id: "p2".into(),
                    name: "Game".into(),
                    updated_at: 2,
                },
            ],
            Some("p2"),
        );
        let (hmenu, actions) = build_hmenu(&model).expect("CreatePopupMenu");
        assert_eq!(actions.len(), 4);
        assert_eq!(actions[0].1, TrayAction::OpenApp);
        assert_eq!(actions[1].1, TrayAction::ApplyProfile("p1".into()));
        assert_eq!(actions[2].1, TrayAction::ApplyProfile("p2".into()));
        assert_eq!(actions[3].1, TrayAction::Quit);
        unsafe {
            DestroyMenu(hmenu);
        }
    }

    #[test]
    fn resolves_sibling_zerorgb_app_exe() {
        let p = resolve_app_exe(Some(Path::new(r"C:\Program Files\zerorgb\zerorgb.exe")));
        assert_eq!(
            p,
            Some(PathBuf::from(r"C:\Program Files\zerorgb\zerorgb-app.exe"))
        );
    }

    #[test]
    fn one_tray_click_maps_to_exactly_one_callback_action() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_RBUTTONUP};

        let left_click_sequence = [WM_LBUTTONUP, NIN_SELECT];
        let open_actions: Vec<_> = left_click_sequence
            .into_iter()
            .filter_map(tray_callback_action)
            .collect();
        assert_eq!(open_actions, vec![TrayCallback::Open]);

        assert_eq!(
            tray_callback_action(NIN_KEYSELECT),
            Some(TrayCallback::Open)
        );

        let right_click_sequence = [WM_RBUTTONUP, WM_CONTEXTMENU];
        let menu_actions: Vec<_> = right_click_sequence
            .into_iter()
            .filter_map(tray_callback_action)
            .collect();
        assert_eq!(menu_actions, vec![TrayCallback::ContextMenu]);
    }
}
