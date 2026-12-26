//! Foreground-application auto-profile switching.
//!
//! The foreground hook is only started when at least one rule is configured, and stopped if all rules
//! are removed. Platform-specific foreground detection is injected via [`ForegroundWatcher`].

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{broadcast, mpsc};
use zerorgb_core::AppPaths;
use zerorgb_runtime::Runtime;

use crate::events::AppEvent;
use crate::profiles::types::AutoProfileRule;
use crate::profiles::{self, apply, ProfileStore};
use crate::watchers::{ForegroundHelper, ForegroundHook, ForegroundWatcher};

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

/// Dependencies required by [`AutoProfileManager`] to apply profiles on foreground switches.
#[derive(Clone)]
pub struct AutoProfileContext {
    pub runtime: Arc<Runtime>,
    pub profiles: Arc<ProfileStore>,
    pub apply_depth: Arc<AtomicUsize>,
    pub paths: AppPaths,
    pub events: broadcast::Sender<AppEvent>,
    pub tokio_handle: tokio::runtime::Handle,
}

struct Inner {
    rules: Vec<AutoProfileRule>,
    state: AutoSwitchState,
    hook: Option<Box<dyn ForegroundHook>>,
}

struct DepthGuard<'a>(&'a AtomicUsize);

impl Drop for DepthGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Manages foreground-app auto-profile switching using an injected [`ForegroundWatcher`].
pub struct AutoProfileManager {
    watcher: Arc<dyn ForegroundWatcher>,
    inner: Mutex<Inner>,
    ctx: Mutex<Option<AutoProfileContext>>,
    tx: Mutex<Option<mpsc::UnboundedSender<Option<String>>>>,
}

impl AutoProfileManager {
    pub fn new(watcher: Arc<dyn ForegroundWatcher>) -> Arc<Self> {
        Arc::new(Self {
            watcher,
            inner: Mutex::new(Inner {
                rules: vec![],
                state: AutoSwitchState::default(),
                hook: None,
            }),
            ctx: Mutex::new(None),
            tx: Mutex::new(None),
        })
    }

    /// Attach the live runtime/profile context so rule changes can start the foreground hook.
    pub fn attach(&self, ctx: AutoProfileContext) {
        *self.ctx.lock().unwrap_or_else(PoisonError::into_inner) = Some(ctx);
    }

    /// Synchronize configured rules; starts the foreground hook when non-empty and stops it when
    /// empty (or when no runtime context is attached).
    pub fn sync_rules(self: &Arc<Self>, rules: Vec<AutoProfileRule>) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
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
            let Some(handle) = self
                .ctx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .map(|c| c.tokio_handle.clone())
            else {
                return;
            };
            let sender = self.ensure_worker(&handle);
            guard.hook = self.watcher.start(sender);
        }
    }

    /// Currently auto-applied profile id, if an auto-profile rule is active.
    pub fn current_applied_id(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .state
            .auto_active
            .as_ref()
            .map(|a| a.applied_profile_id.clone())
    }

    /// Called when the user manually applies a profile (UI or HTTP API).
    pub fn on_manual_profile_change(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.state.on_manual_profile_change();
    }

    /// List unique running process executable names reported by the [`ForegroundWatcher`].
    pub fn list_processes(&self) -> Vec<String> {
        self.watcher.list_processes()
    }

    pub async fn helper_status(&self) -> ForegroundHelper {
        self.watcher.helper_status().await
    }

    pub async fn install_helper(&self) -> std::result::Result<ForegroundHelper, String> {
        self.watcher.install_helper().await
    }

    pub fn shutdown(&self) {
        let hook = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            guard.state.auto_active = None;
            guard.hook.take()
        };
        *self.tx.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(h) = hook {
            h.stop();
        }
    }

    fn ensure_worker(
        self: &Arc<Self>,
        handle: &tokio::runtime::Handle,
    ) -> mpsc::UnboundedSender<Option<String>> {
        let mut tx_guard = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = tx_guard.as_ref() {
            if !tx.is_closed() {
                return tx.clone();
            }
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<Option<String>>();
        let mgr = Arc::clone(self);
        handle.spawn(async move {
            while let Some(exe) = rx.recv().await {
                mgr.handle_foreground(exe.as_deref());
            }
        });
        *tx_guard = Some(tx.clone());
        tx
    }

    pub fn handle_foreground(&self, exe: Option<&str>) {
        let Some(ctx) = self
            .ctx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return;
        };
        let manual_active = ctx.profiles.active();
        let action = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let rules = guard.rules.clone();
            guard
                .state
                .on_foreground(exe, &rules, manual_active.as_deref(), |id| {
                    ctx.profiles.get(id).is_ok()
                })
        };
        match action {
            SwitchAction::None => {}
            SwitchAction::Apply { exe, profile_id } => {
                if let Ok(profile) = ctx.profiles.get(&profile_id) {
                    tracing::info!(
                        exe = %exe,
                        profile = %profile.name,
                        id = %profile.id,
                        "auto-profile: switched"
                    );
                    ctx.apply_depth.fetch_add(1, Ordering::Acquire);
                    let _guard = DepthGuard(&ctx.apply_depth);
                    let touched = apply::apply(&ctx.runtime, &profile, &ctx.paths);
                    profiles::emit_device_states(&ctx.events, &ctx.runtime, &touched);
                }
            }
            SwitchAction::Restore { profile_id } => {
                if let Ok(profile) = ctx.profiles.get(&profile_id) {
                    tracing::info!(
                        profile = %profile.name,
                        id = %profile.id,
                        "auto-profile: restored previous profile"
                    );
                    ctx.apply_depth.fetch_add(1, Ordering::Acquire);
                    let _guard = DepthGuard(&ctx.apply_depth);
                    let touched = apply::apply(&ctx.runtime, &profile, &ctx.paths);
                    profiles::emit_device_states(&ctx.events, &ctx.runtime, &touched);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watchers::NoopForegroundWatcher;
    use std::sync::atomic::AtomicBool;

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

    #[tokio::test]
    async fn manager_starts_and_stops_injected_foreground_hook() {
        struct MockHook(Arc<AtomicBool>);
        impl ForegroundHook for MockHook {
            fn stop(self: Box<Self>) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        struct MockWatcher {
            started: Arc<AtomicBool>,
            stopped: Arc<AtomicBool>,
        }
        impl ForegroundWatcher for MockWatcher {
            fn start(
                &self,
                _tx: mpsc::UnboundedSender<Option<String>>,
            ) -> Option<Box<dyn ForegroundHook>> {
                self.started.store(true, Ordering::SeqCst);
                Some(Box::new(MockHook(Arc::clone(&self.stopped))))
            }
            fn list_processes(&self) -> Vec<String> {
                vec!["demo.exe".into()]
            }
        }

        let started = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let watcher = Arc::new(MockWatcher {
            started: Arc::clone(&started),
            stopped: Arc::clone(&stopped),
        });
        let mgr = AutoProfileManager::new(watcher);
        assert_eq!(mgr.list_processes(), vec!["demo.exe".to_string()]);

        let dir = tempfile::tempdir().unwrap();
        let rt = zerorgb_runtime::Runtime::start_with(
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
        let profiles = Arc::new(ProfileStore::load(
            Some(dir.path().join("config.json")),
            Arc::new(crate::secrets::MemorySecretStore::new()),
        ));
        let (events, _) = broadcast::channel(16);
        let paths = AppPaths::with_config_dir(dir.path());
        mgr.attach(AutoProfileContext {
            runtime: Arc::clone(&rt),
            profiles,
            apply_depth: Arc::new(AtomicUsize::new(0)),
            paths,
            events,
            tokio_handle: tokio::runtime::Handle::current(),
        });

        mgr.sync_rules(vec![rule("demo.exe", "p_default")]);
        assert!(started.load(Ordering::SeqCst));
        assert!(!stopped.load(Ordering::SeqCst));

        mgr.sync_rules(vec![]);
        assert!(stopped.load(Ordering::SeqCst));
        mgr.shutdown();
        rt.shutdown();
    }

    #[test]
    fn noop_watcher_manager_never_starts_hook() {
        let mgr = AutoProfileManager::new(Arc::new(NoopForegroundWatcher));
        assert_eq!(mgr.list_processes(), Vec::<String>::new());
        mgr.sync_rules(vec![rule("game.exe", "p_default")]);
        assert_eq!(mgr.current_applied_id(), None);
        mgr.shutdown();
    }
}
