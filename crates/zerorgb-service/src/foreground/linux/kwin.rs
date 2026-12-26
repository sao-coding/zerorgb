//! KDE Plasma: a script inside KWin reports the active window. It only lives while it is needed;
//! nothing is installed.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio_stream::StreamExt;
use zbus::Connection;

use super::{process_name_of, Desktop, Foreground};

pub(super) const SERVICE: &str = "org.kde.KWin";
const PATH: &str = "/dev/zerorgb/Foreground";
const NAME: &str = "zerorgb-foreground";
const STARTUP_SECS: u32 = 15;

/// `windowActivated` and `activeWindow` are Plasma 6; Plasma 5 says `client`.
const SCRIPT: &str = r#"
function report(window) {
    callDBus("{bus}", "{path}", "dev.zerorgb.Foreground", "Report", String(window ? window.pid : 0));
}
(workspace.windowActivated || workspace.clientActivated).connect(report);
report(workspace.activeWindow || workspace.activeClient);
"#;

#[zbus::proxy(
    interface = "org.kde.kwin.Scripting",
    default_service = "org.kde.KWin",
    default_path = "/Scripting",
    gen_blocking = false
)]
trait Scripting {
    #[zbus(name = "loadScript")]
    fn load_script(&self, path: &str, name: &str) -> zbus::Result<i32>;
    #[zbus(name = "unloadScript")]
    fn unload_script(&self, name: &str) -> zbus::Result<bool>;
    #[zbus(name = "start")]
    fn start(&self) -> zbus::Result<()>;
}

struct Reports(Arc<Foreground>);

#[zbus::interface(name = "dev.zerorgb.Foreground")]
impl Reports {
    /// A string, because KWin sends JavaScript numbers as either integer or double.
    fn report(&self, pid: &str) {
        self.0
            .set_desktop(Desktop::Process(pid.parse().ok().and_then(process_name_of)));
    }
}

pub(super) async fn watch(
    bus: &Connection,
    foreground: &Arc<Foreground>,
    stop: oneshot::Receiver<()>,
) {
    tokio::select! {
        _ = stop => {}
        ended = run(bus, foreground) => if let Err(e) = ended {
            tracing::warn!("auto-profile: KWin: {e}");
        }
    }
    if let Ok(scripting) = ScriptingProxy::new(bus).await {
        let _ = scripting.unload_script(NAME).await;
    }
}

async fn run(bus: &Connection, foreground: &Arc<Foreground>) -> zbus::Result<()> {
    bus.object_server()
        .at(PATH, Reports(Arc::clone(foreground)))
        .await?;
    let scripting = ScriptingProxy::new(bus).await?;
    // Every restart of KWin.
    let mut owners = scripting.inner().receive_owner_changed().await?;
    load_when_ready(bus, &scripting).await?;
    while let Some(owner) = owners.next().await {
        foreground.set_desktop(Desktop::Unknown);
        if owner.is_some() {
            load_when_ready(bus, &scripting).await?;
        }
    }
    Ok(())
}

/// KWin takes its bus name some time before it accepts scripts.
async fn load_when_ready(bus: &Connection, scripting: &ScriptingProxy<'_>) -> zbus::Result<()> {
    for _ in 0..STARTUP_SECS {
        match load(bus, scripting).await {
            Ok(()) => return Ok(()),
            Err(e) => tracing::debug!("auto-profile: KWin is not ready: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    load(bus, scripting).await
}

async fn load(bus: &Connection, scripting: &ScriptingProxy<'_>) -> zbus::Result<()> {
    let own_name = bus
        .unique_name()
        .map(ToString::to_string)
        .unwrap_or_default();
    let script = SCRIPT.replace("{bus}", &own_name).replace("{path}", PATH);
    let io = |e| zbus::Error::InputOutput(Arc::new(e));
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map_or_else(std::env::temp_dir, Into::into);
    // A new file with a random name that only this user can read; deleted when dropped, also when
    // this future is cancelled.
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{NAME}-"))
        .suffix(".js")
        .tempfile_in(dir)
        .map_err(io)?;
    std::io::Write::write_all(&mut file, script.as_bytes()).map_err(io)?;
    let file = file.into_temp_path();
    // Left over from a run that crashed; a loaded name is refused.
    let _ = scripting.unload_script(NAME).await;
    let id = scripting.load_script(&file.to_string_lossy(), NAME).await;
    let started = scripting.start().await;
    // KWin reads the file when the script starts, which may be after the answer.
    tokio::time::sleep(Duration::from_secs(1)).await;
    drop(file);
    started?;
    if id? < 0 {
        return Err(zbus::Error::Failure("the script was refused".into()));
    }
    Ok(())
}
