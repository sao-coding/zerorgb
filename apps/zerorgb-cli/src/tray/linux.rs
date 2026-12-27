//! Linux StatusNotifierItem tray via `ksni` 0.3 (pure Rust on `zbus`, no libdbus, no GTK).

use ksni::menu::{CheckmarkItem, MenuItem as KsniMenuItem, StandardItem, SubMenu};
use ksni::{Handle, Icon, OfflineReason, Tray, TrayMethods};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{TrayAction, TrayMenuItem, TrayMenuModel, TraySubmenuItem};

const ICON_32_PNG: &[u8] = include_bytes!("../../../zerorgb/src-tauri/icons/32x32.png");
const ICON_64_PNG: &[u8] = include_bytes!("../../../zerorgb/src-tauri/icons/64x64.png");

fn decode_png_argb(bytes: &[u8]) -> Option<Icon> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = (img.width() as i32, img.height() as i32);
    let mut data = Vec::with_capacity(img.as_raw().len());
    let (pixels, _) = img.as_raw().as_chunks::<4>();
    for px in pixels {
        // StatusNotifierItem pixmaps are network-byte-order ARGB32.
        data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    Some(Icon {
        width,
        height,
        data,
    })
}

fn load_icons() -> Vec<Icon> {
    [ICON_32_PNG, ICON_64_PNG]
        .into_iter()
        .filter_map(decode_png_argb)
        .collect()
}

struct LinuxTray {
    model: TrayMenuModel,
    icons: Vec<Icon>,
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
    logged_missing_watcher: Arc<AtomicBool>,
}

impl Tray for LinuxTray {
    fn id(&self) -> String {
        "zerorgb".into()
    }

    fn title(&self) -> String {
        "zerorgb".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.on_action)(TrayAction::OpenApp);
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        if !self.logged_missing_watcher.swap(true, Ordering::Relaxed) {
            tracing::info!(
                "tray: StatusNotifierWatcher unavailable ({reason:?}); continuing without tray icon until one appears"
            );
        }
        true
    }

    fn watcher_online(&self) {
        self.logged_missing_watcher.store(false, Ordering::Relaxed);
        tracing::info!("tray: StatusNotifierWatcher came online");
    }

    fn menu(&self) -> Vec<KsniMenuItem<Self>> {
        self.model
            .items
            .iter()
            .map(|item| match item {
                TrayMenuItem::Action { label, action } => {
                    let action = action.clone();
                    StandardItem {
                        label: label.clone(),
                        activate: Box::new(move |this: &mut Self| {
                            (this.on_action)(action.clone());
                        }),
                        ..Default::default()
                    }
                    .into()
                }
                TrayMenuItem::Submenu { label, items } => SubMenu {
                    label: label.clone(),
                    submenu: items
                        .iter()
                        .map(|sub| match sub {
                            TraySubmenuItem::Profile { id, label, checked } => {
                                let id = id.clone();
                                CheckmarkItem {
                                    label: label.clone(),
                                    checked: *checked,
                                    activate: Box::new(move |this: &mut Self| {
                                        (this.on_action)(TrayAction::ApplyProfile(id.clone()));
                                    }),
                                    ..Default::default()
                                }
                                .into()
                            }
                            TraySubmenuItem::Disabled { label } => StandardItem {
                                label: label.clone(),
                                enabled: false,
                                ..Default::default()
                            }
                            .into(),
                        })
                        .collect(),
                    ..Default::default()
                }
                .into(),
                TrayMenuItem::Separator => KsniMenuItem::Separator,
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct BackendHandle {
    handle: Handle<LinuxTray>,
}

impl BackendHandle {
    pub async fn update(&self, model: TrayMenuModel) {
        let _ = self
            .handle
            .update(move |tray| {
                tray.model = model;
            })
            .await;
    }

    pub async fn shutdown(self) {
        self.handle.shutdown().await;
    }
}

pub async fn start(
    initial: TrayMenuModel,
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
) -> Option<BackendHandle> {
    let tray = LinuxTray {
        model: initial,
        icons: load_icons(),
        on_action,
        logged_missing_watcher: Arc::new(AtomicBool::new(false)),
    };
    match tray.spawn().await {
        Ok(handle) => Some(BackendHandle { handle }),
        Err(e) => {
            tracing::info!(
                "tray: could not register StatusNotifierItem ({e}); continuing without tray"
            );
            None
        }
    }
}

fn without_app_dir(value: &str, app_dir: &str) -> Option<String> {
    if app_dir.is_empty() || !value.contains(app_dir) {
        return None;
    }
    let rest: Vec<&str> = value
        .split(':')
        .filter(|path| !path.is_empty() && !path.starts_with(app_dir))
        .collect();
    Some(rest.join(":"))
}

fn system_command(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    if let Ok(app_dir) = std::env::var("APPDIR") {
        for (name, value) in std::env::vars_os() {
            if let Some(s) = value.to_str() {
                if let Some(cleaned) = without_app_dir(s, &app_dir) {
                    if cleaned.is_empty() {
                        command.env_remove(&name);
                    } else {
                        command.env(&name, cleaned);
                    }
                }
            }
        }
        command.env_remove("GTK_THEME");
    }
    command
}

fn resolve_app_command(appimage: Option<&OsStr>, current_exe: Option<&Path>) -> OsString {
    if let Some(appimage) = appimage.filter(|v| !v.is_empty()) {
        return appimage.to_os_string();
    }
    if let Some(sibling) = current_exe
        .and_then(Path::parent)
        .map(|d| d.join("zerorgb-app"))
    {
        if sibling.is_file() {
            return sibling.into_os_string();
        }
    }
    OsString::from("zerorgb-app")
}

pub fn launch_app() {
    let appimage = std::env::var_os("APPIMAGE");
    let exe = std::env::current_exe().ok();
    let program = resolve_app_command(appimage.as_deref(), exe.as_deref());
    match system_command(&program).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => {
            tracing::warn!(
                "tray: failed to launch {}: {e}",
                Path::new(&program).display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_embedded_png_icons_as_argb32() {
        let icons = load_icons();
        assert_eq!(icons.len(), 2);
        assert_eq!((icons[0].width, icons[0].height), (32, 32));
        assert_eq!(icons[0].data.len(), 32 * 32 * 4);
        assert_eq!((icons[1].width, icons[1].height), (64, 64));
        assert_eq!(icons[1].data.len(), 64 * 64 * 4);
    }

    #[test]
    fn resolves_appimage_sibling_or_path() {
        assert_eq!(
            resolve_app_command(Some(OsStr::new("/opt/zerorgb.AppImage")), None),
            OsString::from("/opt/zerorgb.AppImage")
        );

        let dir = tempfile::tempdir().unwrap();
        let fake_daemon = dir.path().join("zerorgb");
        let fake_app = dir.path().join("zerorgb-app");
        std::fs::write(&fake_app, b"").unwrap();
        assert_eq!(
            resolve_app_command(None, Some(&fake_daemon)),
            fake_app.into_os_string()
        );

        let dir2 = tempfile::tempdir().unwrap();
        assert_eq!(
            resolve_app_command(None, Some(&dir2.path().join("zerorgb"))),
            OsString::from("zerorgb-app")
        );
    }
}
