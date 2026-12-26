//! Foreground program and running programs.
//!
//! X11 tells every program which window is active. Wayland does not, so each desktop needs its own
//! way: a script in KWin, an extension in GNOME Shell, a protocol of the wlroots compositors. The X11
//! watch keeps running next to them for the windows (most games) that go through XWayland.

use std::collections::BTreeMap;
use std::sync::{mpsc as std_mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

mod gnome;
mod kwin;
mod toplevel;
mod x11;

pub(super) use gnome::{helper, install_helper};

type Sender = mpsc::UnboundedSender<Option<String>>;

/// What the desktop says about the window in front.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Desktop {
    /// Nothing: only the X11 watch counts.
    Unknown,
    /// Its program, for Wayland and X11 windows alike.
    Process(Option<String>),
    /// A program guessed from the app id; the X11 watch knows its own windows better.
    AppId(Option<String>),
}

struct State {
    x11: Option<String>,
    desktop: Desktop,
    sent: Option<String>,
    /// Nothing was sent yet, so even "no program" is news.
    first: bool,
}

/// Combines the sources and reports changes.
struct Foreground {
    state: Mutex<State>,
    sender: Sender,
}

impl Foreground {
    fn new(sender: Sender) -> Self {
        Self {
            state: Mutex::new(State {
                x11: None,
                desktop: Desktop::Unknown,
                sent: None,
                first: true,
            }),
            sender,
        }
    }

    fn set_x11(&self, program: Option<String>) {
        self.update(|s| s.x11 = program);
    }

    fn set_desktop(&self, desktop: Desktop) {
        self.update(|s| s.desktop = desktop);
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        let now = match &state.desktop {
            Desktop::Unknown => state.x11.clone(),
            Desktop::Process(program) => program.clone(),
            Desktop::AppId(program) => state.x11.clone().or_else(|| program.clone()),
        };
        if state.first || state.sent != now {
            state.first = false;
            state.sent.clone_from(&now);
            let _ = self.sender.send(now);
        }
    }
}

pub(super) struct HookHandle {
    _x11: Option<x11::Watch>,
    desktop: Option<(oneshot::Sender<()>, std_mpsc::Receiver<()>)>,
}

impl HookHandle {
    pub(super) fn stop(self) {
        if let Some((stop, stopped)) = self.desktop {
            let _ = stop.send(());
            // Long enough to take the script out of KWin.
            let _ = stopped.recv_timeout(Duration::from_millis(500));
        }
        tracing::info!("auto-profile: foreground hook stopped");
    }
}

#[allow(clippy::unnecessary_wraps)]
pub(super) fn start_hook(sender: Sender) -> Option<HookHandle> {
    let foreground = Arc::new(Foreground::new(sender));
    let x11 = x11::watch(Arc::clone(&foreground));
    let desktop = is_wayland().then(|| {
        let (stop, stop_requested) = oneshot::channel();
        let (done, stopped) = std_mpsc::channel();
        tokio::spawn(async move {
            watch_desktop(foreground, stop_requested).await;
            let _ = done.send(());
        });
        (stop, stopped)
    });
    tracing::info!("auto-profile: foreground hook started");
    Some(HookHandle { _x11: x11, desktop })
}

fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

async fn watch_desktop(foreground: Arc<Foreground>, mut stop: oneshot::Receiver<()>) {
    let bus = zbus::Connection::session().await;
    if let Ok(bus) = &bus {
        if has_owner(bus, kwin::SERVICE).await {
            return kwin::watch(bus, &foreground, stop).await;
        }
        if has_owner(bus, gnome::SERVICE).await {
            tokio::select! {
                _ = &mut stop => {}
                ended = gnome::watch(bus, &foreground) => {
                    if let Err(e) = ended {
                        tracing::warn!("auto-profile: GNOME Shell: {e}");
                    }
                }
            }
            return;
        }
    }
    match toplevel::watch(foreground) {
        Ok(_watch) => {
            let _ = stop.await;
        }
        Err(e) => tracing::warn!(
            "auto-profile: only X11 windows are seen, this compositor does not name the others: {e}"
        ),
    }
}

async fn has_owner(bus: &zbus::Connection, name: &str) -> bool {
    let Ok(dbus) = zbus::fdo::DBusProxy::new(bus).await else {
        return false;
    };
    match name.try_into() {
        Ok(name) => dbus.name_has_owner(name).await.unwrap_or(false),
        Err(_) => false,
    }
}

fn process_name_of(pid: i32) -> Option<String> {
    u32::try_from(pid)
        .ok()
        .filter(|p| *p != 0)
        .and_then(process_name)
}

fn base_name(path: &str) -> Option<String> {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Name shown for a process. Windows programs under Wine / Proton keep their `.exe` name (the
/// executable itself is only Wine's loader), so rules can be shared with Windows.
fn display_name(argv0: &str, exe: &str) -> Option<String> {
    base_name(argv0)
        .filter(|n| n.to_ascii_lowercase().ends_with(".exe"))
        .or_else(|| base_name(exe.trim_end_matches(" (deleted)")))
}

fn process_name(pid: u32) -> Option<String> {
    let dir = std::path::PathBuf::from(format!("/proc/{pid}"));
    // Only readable for the user's own processes; kernel threads have none.
    let exe = std::fs::read_link(dir.join("exe")).ok()?;
    let cmdline = std::fs::read(dir.join("cmdline")).unwrap_or_default();
    let argv0 = cmdline.split(|b| *b == 0).next().unwrap_or_default();
    display_name(&String::from_utf8_lossy(argv0), &exe.to_string_lossy())
}

/// Running programs by lower-case name.
fn running() -> BTreeMap<String, String> {
    let mut seen = BTreeMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = entry.file_name().to_str().and_then(|n| n.parse().ok());
        if let Some(name) = pid.and_then(process_name) {
            seen.entry(name.to_ascii_lowercase()).or_insert(name);
        }
    }
    seen
}

pub(super) fn list_processes() -> Vec<String> {
    running().into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_native_and_wine_processes() {
        let name = |argv0, exe| display_name(argv0, exe).unwrap();
        assert_eq!(name("firefox", "/usr/lib/firefox/firefox"), "firefox");
        assert_eq!(
            name(r"Z:\games\Game.EXE", "/opt/proton/bin/wine64-preloader"),
            "Game.EXE"
        );
        assert_eq!(name("", "/usr/bin/foo (deleted)"), "foo");
        assert_eq!(display_name("", ""), None);
    }

    #[test]
    fn combines_x11_and_the_desktop() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let fg = Foreground::new(tx);
        let mut reported = || std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        let name = |s: &str| Some(s.to_owned());

        fg.set_x11(None);
        assert_eq!(reported(), [None]);
        fg.set_x11(name("game.exe"));
        fg.set_x11(name("game.exe"));
        assert_eq!(reported(), [name("game.exe")]);

        // A compositor that names Wayland windows only by their app id: X11 knows better.
        fg.set_desktop(Desktop::AppId(name("steam_app_1")));
        assert_eq!(reported(), []);
        fg.set_x11(None);
        fg.set_desktop(Desktop::AppId(name("foot")));
        assert_eq!(reported(), [name("steam_app_1"), name("foot")]);

        // A desktop that knows the process of every window.
        fg.set_desktop(Desktop::Process(None));
        fg.set_x11(name("game.exe"));
        fg.set_desktop(Desktop::Process(name("game.exe")));
        assert_eq!(reported(), [None, name("game.exe")]);
        fg.set_desktop(Desktop::Unknown);
        assert_eq!(reported(), []);
    }

    /// For a look at a real desktop: prints the program in front while windows change.
    #[test]
    #[ignore = "needs a desktop session"]
    fn watch_the_desktop() {
        let seconds = std::env::var("SECONDS_TO_WATCH").map_or(10, |s| s.parse().unwrap());
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .try_init();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let hook = start_hook(tx).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        while std::time::Instant::now() < end {
            while let Ok(program) = rx.try_recv() {
                println!("front: {}", program.as_deref().unwrap_or("-"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let stopping = std::time::Instant::now();
        hook.stop();
        println!("stopped in {:?}", stopping.elapsed());
    }

    #[test]
    fn lists_this_process() {
        let me = process_name(std::process::id()).unwrap();
        assert!(list_processes().iter().any(|n| n.eq_ignore_ascii_case(&me)));
    }
}
