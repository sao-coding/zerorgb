//! wlroots compositors (Sway, Hyprland, labwc, Wayfire, niri, …) list the windows with their app id
//! through `zwlr_foreign_toplevel_manager_v1`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use wayland_client::backend::ObjectId;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_callback, wl_registry};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle},
    zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager},
};

use super::{base_name, running, Desktop, Foreground};

/// Ends the thread when dropped.
pub(super) struct Watch {
    stop: Arc<AtomicBool>,
    conn: Connection,
    queue: QueueHandle<Windows>,
    join: Option<JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The answer wakes the thread.
        self.conn.display().sync(&self.queue, ());
        let _ = self.conn.flush();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[derive(Default)]
struct Window {
    app_id: String,
    active: bool,
}

struct Windows {
    foreground: Arc<Foreground>,
    open: HashMap<ObjectId, Window>,
    active: Option<String>,
}

impl Windows {
    fn report(&mut self) {
        let active = self
            .open
            .values()
            .find(|w| w.active)
            .map(|w| w.app_id.clone());
        if active != self.active {
            let program = active.as_deref().and_then(program_for);
            self.active = active;
            self.foreground.set_desktop(Desktop::AppId(program));
        }
    }
}

pub(super) fn watch(
    foreground: Arc<Foreground>,
) -> Result<Watch, Box<dyn std::error::Error + Send + Sync>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut events) = registry_queue_init::<Windows>(&conn)?;
    let queue = events.handle();
    let _manager: Manager = globals.bind(&queue, 1..=3, ())?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let mut windows = Windows {
        foreground,
        open: HashMap::new(),
        active: None,
    };
    let join = std::thread::Builder::new()
        .name("zerorgb-fg-wayland".into())
        .spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                if let Err(e) = events.blocking_dispatch(&mut windows) {
                    tracing::warn!("auto-profile: Wayland watch ended: {e}");
                    windows.foreground.set_desktop(Desktop::Unknown);
                    return;
                }
            }
        })?;
    Ok(Watch {
        stop,
        conn,
        queue,
        join: Some(join),
    })
}

impl Dispatch<Manager, ()> for Windows {
    fn event(
        state: &mut Self,
        _: &Manager,
        event: manager::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let manager::Event::Toplevel { toplevel } = event {
            state.open.insert(toplevel.id(), Window::default());
        }
    }

    event_created_child!(Windows, Manager, [
        manager::EVT_TOPLEVEL_OPCODE => (Handle, ()),
    ]);
}

impl Dispatch<Handle, ()> for Windows {
    fn event(
        state: &mut Self,
        toplevel: &Handle,
        event: handle::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(window) = state.open.get_mut(&toplevel.id()) else {
            return;
        };
        match event {
            handle::Event::AppId { app_id } => window.app_id = app_id,
            handle::Event::State { state } => {
                window.active = state
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|s| u32::from_ne_bytes(*s) == handle::State::Activated as u32);
            }
            handle::Event::Closed => {
                state.open.remove(&toplevel.id());
                toplevel.destroy();
                state.report();
            }
            handle::Event::Done => state.report(),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Windows {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Windows {
    fn event(
        _: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The program behind an app id. The id is the program name, the desktop file name in reverse
/// domain order, or whatever the author chose; the running programs decide.
fn program_for(app_id: &str) -> Option<String> {
    if app_id.is_empty() {
        return None;
    }
    let running = running();
    let find = |name: &str| running.get(&name.to_ascii_lowercase()).cloned();
    find(app_id)
        .or_else(|| find(app_id.rsplit('.').next()?))
        .or_else(|| find(&desktop_file_program(app_id)?))
        .or_else(|| Some(app_id.to_owned()))
}

fn desktop_file_program(app_id: &str) -> Option<String> {
    let home = directories::BaseDirs::new().map(|d| d.data_dir().to_owned());
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(system.split(':').map(PathBuf::from))
        .find_map(|dir| {
            let file = dir.join("applications").join(format!("{app_id}.desktop"));
            exec_program(&std::fs::read_to_string(file).ok()?)
        })
}

/// Program name of the `Exec=` line, without `env` and its variables.
fn exec_program(desktop_file: &str) -> Option<String> {
    let exec = desktop_file.lines().find_map(|l| l.strip_prefix("Exec="))?;
    let program = exec
        .split_whitespace()
        .map(|word| word.trim_matches('"'))
        .find(|word| *word != "env" && !word.contains('='))?;
    base_name(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_of_an_app_id() {
        let me = super::super::process_name(std::process::id()).unwrap();
        assert_eq!(program_for(&me.to_uppercase()), Some(me.clone()));
        assert_eq!(program_for(&format!("org.example.{me}")), Some(me));
        assert_eq!(program_for("no.such.App").as_deref(), Some("no.such.App"));
        assert_eq!(program_for(""), None);
    }

    #[test]
    fn reads_the_exec_line() {
        let exec = |line: &str| exec_program(&format!("[Desktop Entry]\nExec={line}\n"));
        assert_eq!(exec("/usr/bin/foo --new %U").as_deref(), Some("foo"));
        assert_eq!(exec("env A=1 \"/opt/b/bar\" %F").as_deref(), Some("bar"));
        assert_eq!(exec_program("[Desktop Entry]\n"), None);
    }
}
