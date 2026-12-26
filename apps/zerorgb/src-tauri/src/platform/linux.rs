use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use gtk::prelude::*;
use tauri::{AppHandle, Manager, Url, WebviewWindow};

use super::PlatformCapabilities;
use crate::commands::admin::AutostartMethod;

pub const CAPABILITIES: PlatformCapabilities = PlatformCapabilities {
    elevation: false,
    pawnio: false,
    foreground_helper: true,
    autostart: true,
    auto_profile: true,
    app_update: true,
    region_picker: true,
    local_file_dialogs: true,
    open_local_folders: true,
    tray: true,
    screen_capture: true,
    audio_capture: true,
    video_transcode: true,
    // Set dynamically by ProfileService from DisplayPowerWatcher::is_available().
    display_power_watch: false,
    // Set dynamically by ProfileService from SessionLockWatcher::is_available().
    session_lock_watch: false,
};

pub const AUTOSTART_METHOD: AutostartMethod = AutostartMethod::DesktopEntry;

/// A program of the system. An AppImage points its own process at the libraries and data it brings
/// along, and other programs fail with those.
pub fn system_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    for (name, value) in app_image_variables() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
}

/// Like `AppHandle::restart`, but the environment is changed only for the new process: changing the
/// own one is unsound while other threads run. Runs on the main thread, where the tray's GTK
/// objects may be dropped, and saves the profiles like the exit event does.
pub fn restart(app: &AppHandle) -> ! {
    let env = app.env();
    let binary = match tauri::process::current_binary(&env) {
        Ok(binary) => binary,
        Err(e) => {
            tracing::error!("restart: {e}");
            app.restart()
        }
    };
    let handle = app.clone();
    let on_main = app.run_on_main_thread(move || {
        if let Some(st) = handle.try_state::<crate::state::AppState>() {
            let _ = st.service.profiles().flush();
        }
        handle.cleanup_before_exit();
        let mut command = system_command(&binary);
        command.args(env.args_os.iter().skip(1));
        if let Err(e) = command.spawn() {
            tracing::error!("restart {}: {e}", binary.display());
        }
        std::process::exit(0)
    });
    if let Err(e) = on_main {
        tracing::error!("restart: {e}");
        app.restart()
    }
    loop {
        std::thread::park();
    }
}

/// The environment variables an AppImage changed, with the value they have outside of it.
fn app_image_variables() -> Vec<(OsString, Option<String>)> {
    let Ok(app_dir) = std::env::var("APPDIR") else {
        return Vec::new();
    };
    std::env::vars_os()
        .filter_map(|(name, value)| {
            let value = without_app_dir(value.to_str()?, &app_dir)?;
            Some((name, (!value.is_empty()).then_some(value)))
        })
        // Forced to a theme that every AppImage has.
        .chain([("GTK_THEME".into(), None)])
        .collect()
}

/// `value` without the paths inside `app_dir`; `None` when there are none.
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

/// Open `dir` in the file manager without waiting for it.
pub fn open_folder(dir: &Path) -> std::io::Result<()> {
    xdg_open(dir.as_os_str())
}

/// Open `url` in the default browser.
pub fn open_website(url: &Url) -> std::io::Result<()> {
    xdg_open(url.as_str().as_ref())
}

fn xdg_open(target: &OsStr) -> std::io::Result<()> {
    let mut child = system_command("xdg-open").arg(target).spawn()?;
    // Reap it, or it stays a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Not installed from a package that the updater can replace? The bundler writes the package type
/// into the executable.
pub fn is_portable() -> bool {
    tauri::utils::platform::bundle_type().is_none()
}

/// Quit normally on SIGTERM / SIGINT (logout, shutdown, `kill`), so plugins restore their devices.
pub fn quit_on_signals(app: &AppHandle) {
    use tokio::signal::unix::{signal, SignalKind};
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            tracing::warn!("cannot install signal handlers");
            return;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        tracing::info!("quitting on signal");
        let _ = tauri::async_runtime::spawn_blocking(move || crate::system::quit(&app)).await;
    });
}

/// Time of the last click or key press in the region picker. Desktops only bring a window to the
/// front for a program that the user is using right now, and this proves it.
static LAST_INPUT: AtomicU32 = AtomicU32::new(0);
/// The main window is minimized for the region picker. Wayland does not tell.
static PUT_AWAY: AtomicBool = AtomicBool::new(false);

/// Gets `window` out of the way of the region picker.
pub fn put_away(window: &WebviewWindow) {
    PUT_AWAY.store(true, Ordering::Relaxed);
    let _ = window.minimize();
}

/// The reverse of [`put_away`].
pub fn bring_back(window: &WebviewWindow) {
    if !PUT_AWAY.swap(false, Ordering::Relaxed) {
        return;
    }
    let main = window.clone();
    let _ = window.run_on_main_thread(move || {
        if let Ok(w) = main.gtk_window() {
            w.deiconify();
            w.present_with_time(LAST_INPUT.load(Ordering::Relaxed));
        }
    });
}

/// Closes the region picker. The main window comes back first, because GNOME only lets the window
/// in front pass that place on.
pub fn close_picker(picker: &WebviewWindow) {
    if let Some(main) = picker.get_webview_window("main") {
        bring_back(&main);
    }
    let _ = picker.close();
}

/// Makes the region picker fill the monitor at `position`. Wayland does not let a window choose its
/// place, and the panels of the desktop would cover part of it.
pub fn cover_monitor(picker: &WebviewWindow, position: (i32, i32), size: (u32, u32)) {
    // The page handles the mouse, so these events never get to the window around it.
    let _ = picker.with_webview(|page| {
        page.inner().connect_event(|_, event| {
            if event.time() != 0 {
                LAST_INPUT.store(event.time(), Ordering::Relaxed);
            }
            gtk::glib::Propagation::Proceed
        });
    });
    let window = picker.clone();
    let _ = picker.run_on_main_thread(move || {
        let Ok(w) = window.gtk_window() else { return };
        let (Some(screen), display) = (gtk::gdk::Screen::default(), w.display()) else {
            return;
        };
        // GTK counts in scaled pixels on X11; on Wayland the monitor list does so already.
        let scale = if display.type_().name().contains("X11") {
            w.scale_factor()
        } else {
            1
        };
        let middle = |start: i32, length: u32| (start + (length / 2) as i32) / scale;
        let target =
            display.monitor_at_point(middle(position.0, size.0), middle(position.1, size.1));
        let index = (0..display.n_monitors()).find(|i| display.monitor(*i) == target);
        match index {
            Some(i) => w.fullscreen_on_monitor(&screen, i),
            None => w.fullscreen(),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::without_app_dir;

    #[test]
    fn system_programs_do_not_see_the_app_image() {
        let app = "/tmp/.mount_zeroXY";
        let clean = |value| without_app_dir(value, app);
        assert_eq!(clean("/usr/bin:/bin"), None);
        assert_eq!(
            clean("/tmp/.mount_zeroXY/usr/bin/:/usr/bin:/bin").as_deref(),
            Some("/usr/bin:/bin")
        );
        // An empty entry would mean the current directory.
        assert_eq!(clean("/tmp/.mount_zeroXY/usr/lib/:").as_deref(), Some(""));
        assert_eq!(without_app_dir("/usr/bin", ""), None);
    }
}
