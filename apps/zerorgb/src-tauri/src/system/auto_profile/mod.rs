//! Foreground-application auto-profile switching.
//!
//! The foreground hook is only started when at least one rule is configured, and stopped if all rules
//! are removed.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc;

use crate::profiles::types::AutoProfileRule;
use crate::profiles::{self, apply};
use crate::state::AppState;

/// The extension that lets us see the window in front where the desktop keeps it to itself (GNOME
/// on Wayland).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code, reason = "Windows never needs one")]
pub enum Helper {
    Unneeded,
    Missing,
    /// Installed; the desktop starts it at the next login.
    Relogin,
    Active,
}

pub async fn foreground_helper() -> Helper {
    platform::helper().await
}

/// Only on request of the user.
pub async fn install_foreground_helper() -> Result<Helper, String> {
    platform::install_helper().await
}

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
    hook: Option<platform::HookHandle>,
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
            guard.hook = platform::start_hook(sender);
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

/// List unique program names (`.exe` names on Windows) of currently running processes (sorted
/// case-insensitively).
pub fn list_running_processes() -> Vec<String> {
    platform::list_processes()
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
