//! Window, tray, quit and logging helpers.
pub mod admin;
pub mod auto_profile;
pub mod power;
pub mod tray_i18n;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_window_state::{AppHandleExt, StateFlags, WindowExt};

use crate::state::AppState;

pub const MAIN_WINDOW: &str = "main";
pub const WINDOW_STATE_FLAGS: StateFlags = StateFlags::SIZE
    .union(StateFlags::POSITION)
    .union(StateFlags::MAXIMIZED);

const DEFAULT_WIDTH: f64 = 1280.0;
const DEFAULT_HEIGHT: f64 = 800.0;
const MIN_WIDTH: f64 = 960.0;
const MIN_HEIGHT: f64 = 640.0;
const MAX_WORK_FRACTION: f64 = 0.90;

#[derive(Debug, Clone, Copy, PartialEq)]
struct DefaultWindowBounds {
    width: f64,
    height: f64,
    min_width: f64,
    min_height: f64,
    x: f64,
    y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhysicalRect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn default_window_bounds(work_logical: (f64, f64, f64, f64)) -> DefaultWindowBounds {
    let (wx, wy, ww, wh) = work_logical;
    let ww = ww.max(320.0);
    let wh = wh.max(240.0);
    let min_width = MIN_WIDTH.min(ww);
    let min_height = MIN_HEIGHT.min(wh);
    let width = DEFAULT_WIDTH
        .min((ww * MAX_WORK_FRACTION).floor())
        .max(min_width);
    let height = DEFAULT_HEIGHT
        .min((wh * MAX_WORK_FRACTION).floor())
        .max(min_height);
    let x = wx + ((ww - width) / 2.0).max(0.0).round();
    let y = wy + ((wh - height) / 2.0).max(0.0).round();
    DefaultWindowBounds {
        width,
        height,
        min_width,
        min_height,
        x,
        y,
    }
}

fn clamp_outer_rect_to_work_area(rect: PhysicalRect, work: PhysicalRect) -> PhysicalRect {
    let max_w = work.width.max(1);
    let max_h = work.height.max(1);
    let width = rect.width.min(max_w);
    let height = rect.height.min(max_h);
    let max_x = work.x + (max_w.saturating_sub(width)) as i32;
    let max_y = work.y + (max_h.saturating_sub(height)) as i32;
    let x = rect.x.clamp(work.x, max_x.max(work.x));
    let y = rect.y.clamp(work.y, max_y.max(work.y));
    PhysicalRect {
        x,
        y,
        width,
        height,
    }
}

fn monitor_work_logical(m: &Monitor) -> (f64, f64, f64, f64) {
    let scale = m.scale_factor().max(0.5);
    let work = m.work_area();
    (
        f64::from(work.position.x) / scale,
        f64::from(work.position.y) / scale,
        f64::from(work.size.width) / scale,
        f64::from(work.size.height) / scale,
    )
}

fn pick_target_monitor(app: &AppHandle) -> Option<Monitor> {
    if let Ok(cursor) = app.cursor_position() {
        if let Ok(monitors) = app.available_monitors() {
            for m in monitors {
                let pos = m.position();
                let sz = m.size();
                let left = f64::from(pos.x);
                let top = f64::from(pos.y);
                let right = left + f64::from(sz.width);
                let bottom = top + f64::from(sz.height);
                if cursor.x >= left && cursor.x < right && cursor.y >= top && cursor.y < bottom {
                    return Some(m);
                }
            }
        }
    }
    app.primary_monitor().ok().flatten()
}

fn best_monitor_for_rect(monitors: &[Monitor], rect: PhysicalRect) -> Option<&Monitor> {
    let r_left = i64::from(rect.x);
    let r_top = i64::from(rect.y);
    let r_right = r_left + i64::from(rect.width);
    let r_bottom = r_top + i64::from(rect.height);

    monitors.iter().max_by_key(|m| {
        let w = m.work_area();
        let m_left = i64::from(w.position.x);
        let m_top = i64::from(w.position.y);
        let m_right = m_left + i64::from(w.size.width);
        let m_bottom = m_top + i64::from(w.size.height);
        let ix = (r_right.min(m_right) - r_left.max(m_left)).max(0);
        let iy = (r_bottom.min(m_bottom) - r_top.max(m_top)).max(0);
        ix * iy
    })
}

fn clamp_window_to_monitor(w: &WebviewWindow<Wry>) {
    if w.is_maximized().unwrap_or(false) {
        return;
    }
    let Ok(pos) = w.outer_position() else {
        return;
    };
    let Ok(outer) = w.outer_size() else {
        return;
    };
    let Ok(monitors) = w.available_monitors() else {
        return;
    };
    let rect = PhysicalRect {
        x: pos.x,
        y: pos.y,
        width: outer.width,
        height: outer.height,
    };
    let target = best_monitor_for_rect(&monitors, rect)
        .cloned()
        .or_else(|| w.current_monitor().ok().flatten())
        .or_else(|| w.primary_monitor().ok().flatten());
    let Some(monitor) = target else {
        return;
    };
    let wa = monitor.work_area();
    let work = PhysicalRect {
        x: wa.position.x,
        y: wa.position.y,
        width: wa.size.width,
        height: wa.size.height,
    };
    let clamped = clamp_outer_rect_to_work_area(rect, work);
    if clamped.width < outer.width || clamped.height < outer.height {
        if let Ok(inner) = w.inner_size() {
            let chrome_w = outer.width.saturating_sub(inner.width);
            let chrome_h = outer.height.saturating_sub(inner.height);
            let next_inner_w = clamped.width.saturating_sub(chrome_w).max(320);
            let next_inner_h = clamped.height.saturating_sub(chrome_h).max(240);
            let _ = w.set_size(PhysicalSize::new(next_inner_w, next_inner_h));
        }
    }
    if clamped.x != rect.x || clamped.y != rect.y {
        let _ = w.set_position(PhysicalPosition::new(clamped.x, clamped.y));
    }
}

/// Links to websites (`target="_blank"`) ask for a new window, which the webview does not open.
/// Show them in the user's browser instead.
fn open_in_browser(url: Url) {
    if !is_website(&url) {
        tracing::warn!("not opening {url}: not a website");
        return;
    }
    // Starting the browser can take a while and this is the UI thread.
    std::thread::spawn(move || {
        if let Err(e) = crate::platform::open_website(&url) {
            tracing::error!("cannot open {url} in the browser: {e}");
        }
    });
}

fn is_website(url: &Url) -> bool {
    matches!(url.scheme(), "https" | "http")
}

/// Show the window if it exists, otherwise create it. The window is destroyed on close so the
/// WebView2 processes (~230 MB) are released while the app idles in the tray.
pub fn open_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }

    let bounds = pick_target_monitor(app).map_or_else(
        || {
            default_window_bounds((
                0.0,
                0.0,
                DEFAULT_WIDTH / MAX_WORK_FRACTION,
                DEFAULT_HEIGHT / MAX_WORK_FRACTION,
            ))
        },
        |m| default_window_bounds(monitor_work_logical(&m)),
    );

    let built = WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::App("index.html".into()))
        .title("zerorgb")
        .visible(false)
        .inner_size(bounds.width, bounds.height)
        .min_inner_size(bounds.min_width, bounds.min_height)
        .position(bounds.x, bounds.y)
        .on_new_window(|url, _| {
            open_in_browser(url);
            NewWindowResponse::Deny
        })
        .build();
    match built {
        Ok(w) => {
            let _ = w.restore_state(WINDOW_STATE_FLAGS);
            clamp_window_to_monitor(&w);
            let _ = w.show();
            let _ = w.set_focus();
            let handle = app.clone();
            w.on_window_event(move |ev| {
                if matches!(ev, WindowEvent::CloseRequested { .. }) {
                    let _ = handle.save_window_state(WINDOW_STATE_FLAGS);
                }
            });
        }
        Err(e) => {
            tracing::error!("failed to create window: {e}");
        }
    }
}

/// Stop every service and release the devices: drivers run `shutdown()` so plugins restore their
/// state. The one path used by "quit", normal exit and before an app update installer starts.
/// Safe to call more than once.
pub fn shutdown_services(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        if let Some(mqtt) = &state.mqtt {
            mqtt.shutdown();
        }
        if let Some(http) = &state.http {
            http.shutdown();
        }
        if let Some(o) = &state.openrgb {
            o.shutdown();
        }
        state.auto_profile.shutdown();
        if let Some(rt) = &state.runtime {
            rt.shutdown();
        }
    }
}

pub fn quit(app: &AppHandle) {
    shutdown_services(app);
    app.exit(0);
}

/// Tray menu items, kept so their labels can follow the UI language.
pub struct TrayMenu {
    open: MenuItem<Wry>,
    quit: MenuItem<Wry>,
}

/// Relabel the tray menu for `tag` (None = English).
pub fn set_tray_language(app: &AppHandle, tag: Option<&str>) {
    let Some(menu) = app.try_state::<TrayMenu>() else {
        return;
    };
    let l = tray_i18n::labels(tag);
    let _ = menu.open.set_text(l.open);
    let _ = menu.quit.set_text(l.quit);
}

pub fn build_tray(app: &tauri::App, locale: Option<&str>) -> tauri::Result<()> {
    let l = tray_i18n::labels(locale);
    let open = MenuItem::with_id(app, "open", l.open, true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", l.quit, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit_item])?;
    app.manage(TrayMenu {
        open: open.clone(),
        quit: quit_item.clone(),
    });
    let mut tray = TrayIconBuilder::new()
        .tooltip("zerorgb")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => open_window(app),
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                open_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    let tray = tray.build(app)?;
    // The tray lives for the whole process; dropping it would remove the icon.
    #[allow(
        clippy::mem_forget,
        reason = "tray icon must live for the whole process"
    )]
    std::mem::forget(tray);
    Ok(())
}

/// App config dir: `%APPDATA%\zerorgb`, `~/.config/zerorgb` on Linux.
pub fn config_dir() -> Option<std::path::PathBuf> {
    Some(directories::BaseDirs::new()?.config_dir().join("zerorgb"))
}

/// Log dir: `%APPDATA%\zerorgb\logs`.
pub fn log_dir() -> Option<std::path::PathBuf> {
    Some(config_dir()?.join("logs"))
}

/// Default log filter: info for every zerorgb crate (EnvFilter targets are module-path prefixes,
/// so there is no wildcard; keep this list in step with the workspace crates), warn otherwise.
/// zbus warns at every attempt to use a desktop service that is missing.
const DEFAULT_LOG_FILTER: &str = "warn,zerorgb=info,zerorgb_api=info,zerorgb_core=info,\
zerorgb_display=info,zerorgb_engine=info,zerorgb_http=info,zerorgb_mqtt=info,\
zerorgb_nvapi_i2c=info,zerorgb_openrgb=info,zerorgb_pipe=info,zerorgb_plugin=info,\
zerorgb_plugin_host=info,zerorgb_ram=info,zerorgb_runtime=info,zerorgb_transport=info,\
zerorgb_app=info,zerorgb_lib=info,zbus=error";

/// Log to `%APPDATA%\zerorgb\logs\zerorgb.log.<date>` (daily rotation, 7 files kept).
/// Filter with `RUST_LOG`; default is info for zerorgb crates and plugins, warn otherwise.
pub fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    let dir = log_dir()?;
    // tracing-appender prunes old files at build time and prints an error if the dir is missing.
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("zerorgb.log")
        .max_log_files(7)
        .build(&dir)
        .ok()?;
    // The default queue holds 128,000 lines and preallocates about 4 MB up front; a tray app
    // logs a few lines a minute, so 1,024 is plenty (lossy: a burst beyond it is dropped).
    let (writer, guard) = tracing_appender::non_blocking::NonBlockingBuilder::default()
        .buffered_lines_limit(1024)
        .finish(appender);
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG_FILTER));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(writer).with_ansi(false))
        .init();
    Some(guard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_websites_go_to_the_browser() {
        let website = |url| is_website(&Url::parse(url).unwrap());
        assert!(website("https://github.com/sao-coding/zerorgb"));
        assert!(website("http://127.0.0.1:8080/docs"));
        assert!(!website("file:///C:/Windows/System32/calc.exe"));
        assert!(!website("ms-settings:display"));
        assert!(!website("about:blank"));
    }

    #[test]
    fn default_window_bounds_uses_1280x800_on_large_display_and_clamps_laptops() {
        let fhd = default_window_bounds((0.0, 0.0, 1920.0, 1032.0));
        assert_eq!(fhd.width, 1280.0);
        assert_eq!(fhd.height, 800.0);
        assert_eq!(fhd.min_width, 960.0);
        assert_eq!(fhd.min_height, 640.0);
        assert_eq!(fhd.x, 320.0);
        assert_eq!(fhd.y, 116.0);

        // 1366x768 laptop (work area ~1366x720): clamps cleanly to ~90% without exceeding screen.
        let laptop = default_window_bounds((0.0, 0.0, 1366.0, 720.0));
        assert!(laptop.width <= (1366.0_f64 * 0.90).floor());
        assert!(laptop.height <= (720.0_f64 * 0.90).floor());
        assert!(laptop.width >= 960.0);
        assert!(laptop.height >= 640.0);
        assert!(laptop.x >= 0.0 && laptop.y >= 0.0);
    }

    #[test]
    fn clamp_outer_rect_keeps_restored_window_inside_work_area() {
        let work = PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        // Off-screen top-left and disconnected right monitor
        let off = PhysicalRect {
            x: 2400,
            y: -120,
            width: 1200,
            height: 800,
        };
        assert_eq!(
            clamp_outer_rect_to_work_area(off, work),
            PhysicalRect {
                x: 720,
                y: 0,
                width: 1200,
                height: 800,
            }
        );

        // Oversized window shrinks to fit work area
        let huge = PhysicalRect {
            x: -50,
            y: 20,
            width: 2400,
            height: 1400,
        };
        assert_eq!(
            clamp_outer_rect_to_work_area(huge, work),
            PhysicalRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1032,
            }
        );
    }
}
