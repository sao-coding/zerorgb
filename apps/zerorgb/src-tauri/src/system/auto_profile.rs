//! Foreground-application auto-profile switching.
//!
//! Uses `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` on a dedicated thread with a Win32 message loop
//! (no polling). The hook is only started when at least one rule is configured, and stopped if all
//! rules are removed.

use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc;

use crate::profiles::types::AutoProfileRule;
use crate::profiles::{self, apply};
use crate::state::AppState;

/// Pure decision produced by [`AutoSwitchState::on_foreground`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchAction {
    /// No profile change needed.
    None,
    /// Apply `profile_id` for `exe` (without overwriting manual `active_profile`).
    Apply { exe: String, profile_id: String },
    /// Restore the manual profile that was active before auto-switching began.
    Restore { profile_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AutoActive {
    exe: String,
    applied_profile_id: String,
    previous_profile_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct AutoSwitchState {
    auto_active: Option<AutoActive>,
}

impl AutoSwitchState {
    /// Clear any active auto-switch state because the user manually selected a profile.
    pub fn on_manual_profile_change(&mut self) {
        if self.auto_active.take().is_some() {
            tracing::debug!("auto-profile: cleared auto state after manual profile switch");
        }
    }

    /// Evaluate a foreground executable change against `rules`.
    /// `current_manual_active` is `ProfileStore::active()`, `profile_exists` checks whether a
    /// profile id still exists in `ProfileStore`.
    pub fn on_foreground(
        &mut self,
        exe: Option<&str>,
        rules: &[AutoProfileRule],
        current_manual_active: Option<&str>,
        profile_exists: impl Fn(&str) -> bool,
    ) -> SwitchAction {
        let matched = exe.and_then(|name| {
            rules
                .iter()
                .find(|r| r.exe.eq_ignore_ascii_case(name) && profile_exists(&r.profile_id))
                .map(|r| (name.to_owned(), r.profile_id.clone()))
        });

        match (matched, &mut self.auto_active) {
            (Some((exe_name, target_id)), None) => {
                let prev = current_manual_active.map(str::to_owned);
                self.auto_active = Some(AutoActive {
                    exe: exe_name.clone(),
                    applied_profile_id: target_id.clone(),
                    previous_profile_id: prev.clone(),
                });
                if prev.as_deref() == Some(target_id.as_str()) {
                    SwitchAction::None
                } else {
                    SwitchAction::Apply {
                        exe: exe_name,
                        profile_id: target_id,
                    }
                }
            }
            (Some((exe_name, target_id)), Some(active)) => {
                active.exe = exe_name.clone();
                if active.applied_profile_id == target_id {
                    SwitchAction::None
                } else {
                    active.applied_profile_id = target_id.clone();
                    SwitchAction::Apply {
                        exe: exe_name,
                        profile_id: target_id,
                    }
                }
            }
            (None, Some(_)) => {
                let prev = self.auto_active.take().and_then(|a| a.previous_profile_id);
                match prev {
                    Some(pid) if profile_exists(&pid) => SwitchAction::Restore { profile_id: pid },
                    _ => SwitchAction::None,
                }
            }
            (None, None) => SwitchAction::None,
        }
    }
}

struct Inner {
    rules: Vec<AutoProfileRule>,
    state: AutoSwitchState,
    hook: Option<win::HookHandle>,
}

pub struct AutoProfileManager {
    inner: Mutex<Inner>,
    tx: Mutex<Option<mpsc::UnboundedSender<Option<String>>>>,
}

impl AutoProfileManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                rules: vec![],
                state: AutoSwitchState::default(),
                hook: None,
            }),
            tx: Mutex::new(None),
        })
    }

    /// Synchronize configured rules; starts the foreground hook when non-empty and stops it when empty.
    pub fn sync_rules(self: &Arc<Self>, app: &AppHandle, rules: Vec<AutoProfileRule>) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.rules = rules;
        if guard.rules.is_empty() {
            guard.state.auto_active = None;
            if let Some(hook) = guard.hook.take() {
                drop(guard);
                hook.stop();
            }
            return;
        }
        if guard.hook.is_none() {
            let sender = self.ensure_worker(app);
            guard.hook = win::start_hook(sender);
        }
    }

    /// Currently auto-applied profile id, if an auto-profile rule is active.
    pub fn current_applied_id(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .state
            .auto_active
            .as_ref()
            .map(|a| a.applied_profile_id.clone())
    }

    /// Called when the user manually applies a profile (UI or HTTP API).
    pub fn on_manual_profile_change(&self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.state.on_manual_profile_change();
    }

    pub fn shutdown(&self) {
        let hook = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.state.auto_active = None;
            guard.hook.take()
        };
        if let Some(h) = hook {
            h.stop();
        }
    }

    fn ensure_worker(self: &Arc<Self>, app: &AppHandle) -> mpsc::UnboundedSender<Option<String>> {
        let mut tx_guard = self
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tx) = tx_guard.as_ref() {
            if !tx.is_closed() {
                return tx.clone();
            }
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<Option<String>>();
        let mgr = Arc::clone(self);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(exe) = rx.recv().await {
                mgr.handle_foreground(&handle, exe.as_deref());
            }
        });
        *tx_guard = Some(tx.clone());
        tx
    }

    fn handle_foreground(&self, app: &AppHandle, exe: Option<&str>) {
        let Some(app_state) = app.try_state::<AppState>() else {
            return;
        };
        let Some(rt) = app_state.runtime.as_ref() else {
            return;
        };
        let manual_active = app_state.profiles.active();
        let action = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let rules = guard.rules.clone();
            guard
                .state
                .on_foreground(exe, &rules, manual_active.as_deref(), |id| {
                    app_state.profiles.get(id).is_ok()
                })
        };
        match action {
            SwitchAction::None => {}
            SwitchAction::Apply { exe, profile_id } => {
                if let Ok(profile) = app_state.profiles.get(&profile_id) {
                    tracing::info!(
                        exe = %exe,
                        profile = %profile.name,
                        id = %profile.id,
                        "auto-profile: switched"
                    );
                    let _apply = app_state.begin_apply();
                    let touched = apply::apply(rt, &profile);
                    profiles::emit_device_states(app, rt, &touched);
                }
            }
            SwitchAction::Restore { profile_id } => {
                if let Ok(profile) = app_state.profiles.get(&profile_id) {
                    tracing::info!(
                        profile = %profile.name,
                        id = %profile.id,
                        "auto-profile: restored previous profile"
                    );
                    let _apply = app_state.begin_apply();
                    let touched = apply::apply(rt, &profile);
                    profiles::emit_device_states(app, rt, &touched);
                }
            }
        }
    }
}

/// List unique `.exe` names of currently running processes (sorted case-insensitively).
pub fn list_running_processes() -> Vec<String> {
    win::list_processes()
}

#[cfg(windows)]
mod win {
    use std::collections::BTreeMap;
    use std::sync::{mpsc as std_mpsc, OnceLock};
    use std::thread::JoinHandle;
    use tokio::sync::mpsc;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, MAX_PATH};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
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

    // Keep OnceLock unused warning away if needed; HOOK_SENDER is Mutex.
    #[allow(dead_code)]
    static _UNUSED: OnceLock<()> = OnceLock::new();
}

#[cfg(not(windows))]
mod win {
    use std::thread::JoinHandle;
    use tokio::sync::mpsc;

    pub(super) struct HookHandle;
    impl HookHandle {
        pub(super) fn stop(self) {}
    }
    pub(super) fn start_hook(_sender: mpsc::UnboundedSender<Option<String>>) -> Option<HookHandle> {
        let _ = std::marker::PhantomData::<JoinHandle<()>>;
        None
    }
    pub(super) fn list_processes() -> Vec<String> {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(exe: &str, profile_id: &str) -> AutoProfileRule {
        AutoProfileRule {
            exe: exe.into(),
            profile_id: profile_id.into(),
        }
    }

    #[test]
    fn enters_and_restores_manual_profile() {
        let mut st = AutoSwitchState::default();
        let rules = vec![rule("cs2.exe", "p_game")];
        let exists = |id: &str| id == "p_game" || id == "p_default";

        // Case-insensitive match
        let act = st.on_foreground(Some("CS2.EXE"), &rules, Some("p_default"), exists);
        assert_eq!(
            act,
            SwitchAction::Apply {
                exe: "CS2.EXE".into(),
                profile_id: "p_game".into()
            }
        );

        // Switching to another window of same app -> no-op
        let act = st.on_foreground(Some("cs2.exe"), &rules, Some("p_default"), exists);
        assert_eq!(act, SwitchAction::None);

        // Leaving to unmatched app -> restores p_default
        let act = st.on_foreground(Some("explorer.exe"), &rules, Some("p_default"), exists);
        assert_eq!(
            act,
            SwitchAction::Restore {
                profile_id: "p_default".into()
            }
        );
    }

    #[test]
    fn switching_between_two_matched_apps_preserves_original_manual() {
        let mut st = AutoSwitchState::default();
        let rules = vec![rule("cs2.exe", "p_cs2"), rule("code.exe", "p_code")];
        let exists = |id: &str| matches!(id, "p_cs2" | "p_code" | "p_default");

        let act = st.on_foreground(Some("cs2.exe"), &rules, Some("p_default"), exists);
        assert_eq!(
            act,
            SwitchAction::Apply {
                exe: "cs2.exe".into(),
                profile_id: "p_cs2".into()
            }
        );

        let act = st.on_foreground(Some("code.exe"), &rules, Some("p_default"), exists);
        assert_eq!(
            act,
            SwitchAction::Apply {
                exe: "code.exe".into(),
                profile_id: "p_code".into()
            }
        );

        let act = st.on_foreground(Some("notepad.exe"), &rules, Some("p_default"), exists);
        assert_eq!(
            act,
            SwitchAction::Restore {
                profile_id: "p_default".into()
            }
        );
    }

    #[test]
    fn manual_switch_during_auto_cancels_restore() {
        let mut st = AutoSwitchState::default();
        let rules = vec![rule("cs2.exe", "p_game")];
        let exists = |id: &str| matches!(id, "p_game" | "p_default" | "p_manual");

        let _ = st.on_foreground(Some("cs2.exe"), &rules, Some("p_default"), exists);
        st.on_manual_profile_change();

        // Leaving cs2.exe must NOT overwrite user's manual choice.
        let act = st.on_foreground(Some("explorer.exe"), &rules, Some("p_manual"), exists);
        assert_eq!(act, SwitchAction::None);
    }

    #[test]
    fn deleted_target_profile_is_safely_ignored() {
        let mut st = AutoSwitchState::default();
        let rules = vec![rule("cs2.exe", "p_deleted")];
        let exists = |id: &str| id == "p_default";

        let act = st.on_foreground(Some("cs2.exe"), &rules, Some("p_default"), exists);
        assert_eq!(act, SwitchAction::None);
    }
}
