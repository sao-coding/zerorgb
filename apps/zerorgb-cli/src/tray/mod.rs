//! System tray icon and menu for `zerorgb daemon` (`tray` feature).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as backend;
#[cfg(windows)]
use self::windows as backend;

use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use zerorgb_service::profiles::ProfileMeta;
use zerorgb_service::{tray_i18n, AppEvent, ProfileService};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    OpenApp,
    ApplyProfile(String),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraySubmenuItem {
    Profile {
        id: String,
        label: String,
        checked: bool,
    },
    Disabled {
        label: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayMenuItem {
    Action {
        label: String,
        action: TrayAction,
    },
    Submenu {
        label: String,
        items: Vec<TraySubmenuItem>,
    },
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuModel {
    pub items: Vec<TrayMenuItem>,
}

impl TrayMenuModel {
    pub fn from_service_state(
        locale: Option<&str>,
        locales_dir: Option<&Path>,
        profiles: &[ProfileMeta],
        active_id: Option<&str>,
    ) -> Self {
        let labels = tray_i18n::labels_in(locale, locales_dir);
        let profile_items = if profiles.is_empty() {
            vec![TraySubmenuItem::Disabled {
                label: labels.no_profiles,
            }]
        } else {
            profiles
                .iter()
                .map(|p| TraySubmenuItem::Profile {
                    id: p.id.clone(),
                    label: p.name.clone(),
                    checked: active_id == Some(p.id.as_str()),
                })
                .collect()
        };
        Self {
            items: vec![
                TrayMenuItem::Action {
                    label: labels.open,
                    action: TrayAction::OpenApp,
                },
                TrayMenuItem::Submenu {
                    label: labels.profiles,
                    items: profile_items,
                },
                TrayMenuItem::Separator,
                TrayMenuItem::Action {
                    label: labels.quit,
                    action: TrayAction::Quit,
                },
            ],
        }
    }
}

pub struct TrayHandle {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
    backend: Option<backend::BackendHandle>,
}

impl TrayHandle {
    pub async fn start(service: Arc<ProfileService>) -> Self {
        let locales_dir = service.paths().locales_dir.clone();
        let mut locale = service.tray_locale();
        let mut profiles = service.profile_list();
        let mut active = service.profile_active();
        let initial = TrayMenuModel::from_service_state(
            locale.as_deref(),
            Some(&locales_dir),
            &profiles,
            active.as_deref(),
        );

        let tokio_handle = tokio::runtime::Handle::current();
        let svc_action = Arc::clone(&service);
        let on_action: Arc<dyn Fn(TrayAction) + Send + Sync> = Arc::new(move |action| {
            let svc = Arc::clone(&svc_action);
            let handle = tokio_handle.clone();
            match action {
                TrayAction::OpenApp => {
                    std::thread::spawn(backend::launch_app);
                }
                TrayAction::ApplyProfile(id) => {
                    handle.spawn_blocking(move || {
                        if let Err(e) = svc.profile_apply(&id) {
                            tracing::warn!("tray: failed to apply profile {id}: {}", e.message);
                        }
                    });
                }
                TrayAction::Quit => {
                    svc.request_shutdown();
                }
            }
        });

        let backend = backend::start(initial, on_action).await;
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let mut tray_locale_rx = service.subscribe_tray_locale();
        let mut events_rx = service.subscribe_events();
        let backend_updates = backend.clone();
        let svc_refresh = Arc::clone(&service);

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    res = tray_locale_rx.changed() => {
                        if res.is_err() {
                            break;
                        }
                        locale = tray_locale_rx.borrow_and_update().clone();
                    }
                    res = events_rx.recv() => match res {
                        Ok(AppEvent::ProfilesChanged(p)) => {
                            profiles = p.profiles;
                            active = p.active;
                        }
                        Ok(_) => continue,
                        Err(RecvError::Lagged(_)) => {
                            profiles = svc_refresh.profile_list();
                            active = svc_refresh.profile_active();
                        }
                        Err(RecvError::Closed) => break,
                    },
                    res = stop_rx.changed() => {
                        if res.is_err() || *stop_rx.borrow_and_update() {
                            break;
                        }
                        continue;
                    }
                }
                if let Some(b) = &backend_updates {
                    let model = TrayMenuModel::from_service_state(
                        locale.as_deref(),
                        Some(&locales_dir),
                        &profiles,
                        active.as_deref(),
                    );
                    b.update(model).await;
                }
            }
        });

        Self {
            stop_tx,
            task,
            backend,
        }
    }

    pub async fn shutdown(mut self) {
        let _ = self.stop_tx.send_replace(true);
        let _ = self.task.await;
        if let Some(b) = self.backend.take() {
            b.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, name: &str) -> ProfileMeta {
        ProfileMeta {
            id: id.into(),
            name: name.into(),
            updated_at: 1,
        }
    }

    #[test]
    fn tray_menu_model_tracks_empty_profiles_active_check_and_locale() {
        // Empty profiles list shows a disabled placeholder item.
        let empty = TrayMenuModel::from_service_state(Some("en"), None, &[], None);
        assert_eq!(
            empty.items,
            vec![
                TrayMenuItem::Action {
                    label: "Open zerorgb".into(),
                    action: TrayAction::OpenApp,
                },
                TrayMenuItem::Submenu {
                    label: "Profiles".into(),
                    items: vec![TraySubmenuItem::Disabled {
                        label: "No saved profiles".into(),
                    }],
                },
                TrayMenuItem::Separator,
                TrayMenuItem::Action {
                    label: "Quit".into(),
                    action: TrayAction::Quit,
                },
            ]
        );

        // Non-empty profiles list checks only the active profile.
        let list = vec![profile("p1", "Day"), profile("p2", "Night")];
        let with_profiles = TrayMenuModel::from_service_state(Some("en"), None, &list, Some("p2"));
        assert_eq!(
            with_profiles.items[1],
            TrayMenuItem::Submenu {
                label: "Profiles".into(),
                items: vec![
                    TraySubmenuItem::Profile {
                        id: "p1".into(),
                        label: "Day".into(),
                        checked: false,
                    },
                    TraySubmenuItem::Profile {
                        id: "p2".into(),
                        label: "Night".into(),
                        checked: true,
                    },
                ],
            }
        );

        // Locale change updates top-level labels and preserves checked profile.
        let zh_tw = TrayMenuModel::from_service_state(Some("zh-TW"), None, &list, Some("p1"));
        assert_eq!(
            zh_tw.items[0],
            TrayMenuItem::Action {
                label: "開啟 zerorgb".into(),
                action: TrayAction::OpenApp,
            }
        );
        assert_eq!(
            zh_tw.items[1],
            TrayMenuItem::Submenu {
                label: "情境".into(),
                items: vec![
                    TraySubmenuItem::Profile {
                        id: "p1".into(),
                        label: "Day".into(),
                        checked: true,
                    },
                    TraySubmenuItem::Profile {
                        id: "p2".into(),
                        label: "Night".into(),
                        checked: false,
                    },
                ],
            }
        );
        assert_eq!(
            zh_tw.items[3],
            TrayMenuItem::Action {
                label: "結束".into(),
                action: TrayAction::Quit,
            }
        );
    }

    #[test]
    fn tray_menu_model_uses_custom_user_locale_overrides() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("de.json"),
            r#"{"tray":{"open":"Öffnen","profiles":"Profile","noProfiles":"Keine","quit":"Beenden"}}"#,
        )
        .unwrap();
        let model = TrayMenuModel::from_service_state(Some("de"), Some(dir.path()), &[], None);
        assert_eq!(
            model.items[0],
            TrayMenuItem::Action {
                label: "Öffnen".into(),
                action: TrayAction::OpenApp,
            }
        );
        assert_eq!(
            model.items[1],
            TrayMenuItem::Submenu {
                label: "Profile".into(),
                items: vec![TraySubmenuItem::Disabled {
                    label: "Keine".into(),
                }],
            }
        );
        assert_eq!(
            model.items[3],
            TrayMenuItem::Action {
                label: "Beenden".into(),
                action: TrayAction::Quit,
            }
        );
    }
}
