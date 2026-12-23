//! GNOME Shell keeps the focused window to itself, so a small extension of ours tells it.
//!
//! The extension goes into the user's home when the user asks for it. GNOME only looks for new
//! extensions at login, hence the state [`Helper::Relogin`].

use std::path::{Path, PathBuf};

use tokio_stream::StreamExt;
use zbus::Connection;

use super::super::Helper;
use super::{has_owner, is_wayland, process_name_of, Desktop, Foreground};

pub(super) const SERVICE: &str = "org.gnome.Shell";
const UUID: &str = "foreground@zerorgb.dev";

#[zbus::proxy(
    interface = "dev.zerorgb.Foreground",
    default_service = "org.gnome.Shell",
    default_path = "/dev/zerorgb/Foreground",
    gen_blocking = false
)]
trait FocusedWindow {
    fn get(&self) -> zbus::Result<i32>;
    #[zbus(signal)]
    fn changed(&self, pid: i32) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.gnome.Shell.Extensions",
    default_service = "org.gnome.Shell",
    default_path = "/org/gnome/Shell",
    gen_blocking = false
)]
trait Extensions {
    fn enable_extension(&self, uuid: &str) -> zbus::Result<bool>;
    #[zbus(property)]
    fn shell_version(&self) -> zbus::Result<String>;
}

pub(super) async fn watch(bus: &Connection, foreground: &Foreground) -> zbus::Result<()> {
    if let Err(e) = refresh(bus).await {
        tracing::warn!("auto-profile: cannot update the GNOME extension: {e}");
    }
    let window = FocusedWindowProxy::new(bus).await?;
    let mut changes = window.receive_changed().await?;
    let set = |pid: i32| {
        foreground.set_desktop(if pid < 0 {
            // The extension was switched off.
            Desktop::Unknown
        } else {
            Desktop::Process(process_name_of(pid))
        });
    };
    if let Ok(pid) = window.get().await {
        set(pid);
    } else {
        tracing::info!(
            "auto-profile: only X11 windows are seen until the GNOME extension is installed"
        );
    }
    while let Some(change) = changes.next().await {
        set(change.args()?.pid);
    }
    Ok(())
}

pub async fn helper() -> Helper {
    let Some(bus) = gnome_bus().await else {
        return Helper::Unneeded;
    };
    let answers = match FocusedWindowProxy::new(&bus).await {
        Ok(window) => window.get().await.is_ok(),
        Err(_) => false,
    };
    if answers {
        Helper::Active
    } else if installed().is_some_and(|dir| dir.exists())
        && gsettings(&["get", SCHEMA, ENABLED])
            .await
            .is_ok_and(|list| list.contains(UUID))
    {
        Helper::Relogin
    } else {
        Helper::Missing
    }
}

/// Installs and enables the extension.
pub async fn install_helper() -> Result<Helper, String> {
    let Some(bus) = gnome_bus().await else {
        return Ok(Helper::Unneeded);
    };
    let dir = installed().ok_or("no home directory")?;
    let extensions = ExtensionsProxy::new(&bus)
        .await
        .map_err(|e| e.to_string())?;
    let version = extensions
        .shell_version()
        .await
        .map_err(|e| e.to_string())?;
    write(&dir, &version).map_err(|e| format!("{}: {e}", dir.display()))?;

    if gsettings(&["get", SCHEMA, "disable-user-extensions"])
        .await
        .is_ok_and(|v| v == "true")
    {
        return Err("user extensions are switched off in GNOME".into());
    }
    // Works only for an extension GNOME already knows from this login.
    if !extensions.enable_extension(UUID).await.unwrap_or(false) {
        let list = gsettings(&["get", SCHEMA, ENABLED]).await?;
        if let Some(list) = with_extension(&list) {
            gsettings(&["set", SCHEMA, ENABLED, &list]).await?;
        }
    }
    Ok(helper().await)
}

/// Brings an installed extension up to date with this version of the app and of GNOME.
async fn refresh(bus: &Connection) -> Result<(), String> {
    let Some(dir) = installed().filter(|dir| dir.exists()) else {
        return Ok(());
    };
    let version = ExtensionsProxy::new(bus)
        .await
        .map_err(|e| e.to_string())?
        .shell_version()
        .await
        .map_err(|e| e.to_string())?;
    write(&dir, &version).map_err(|e| e.to_string())
}

async fn gnome_bus() -> Option<Connection> {
    if !is_wayland() {
        return None;
    }
    let bus = Connection::session().await.ok()?;
    (has_owner(&bus, SERVICE).await && !has_owner(&bus, super::kwin::SERVICE).await).then_some(bus)
}

fn installed() -> Option<PathBuf> {
    Some(
        directories::BaseDirs::new()?
            .data_dir()
            .join("gnome-shell/extensions")
            .join(UUID),
    )
}

/// `metadata.json` and `extension.js` for a GNOME Shell version. 45 changed how extensions are
/// loaded, so there are two forms.
fn files(shell_version: &str) -> [(&'static str, String); 2] {
    let major: u32 = shell_version
        .split('.')
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(45);
    let (code, versions) = if major < 45 {
        (include_str!("gnome/legacy.js"), 42..=44)
    } else {
        // Extensions that do not list the running version are refused.
        (include_str!("gnome/module.js"), 45..=major.max(60))
    };
    let metadata = serde_json::json!({
        "uuid": UUID,
        "name": "zerorgb foreground window",
        "description": "Tells zerorgb which program is in front, for its automatic profiles.",
        "url": "https://github.com/sao-coding/zerorgb",
        "shell-version": versions.map(|v| v.to_string()).collect::<Vec<_>>(),
        "version": 1,
    });
    [
        ("metadata.json", format!("{metadata:#}\n")),
        (
            "extension.js",
            code.replace("\r\n", "\n").replace(
                "//BODY\n",
                &include_str!("gnome/body.js").replace("\r\n", "\n"),
            ),
        ),
    ]
}

fn write(dir: &Path, shell_version: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, content) in files(shell_version) {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_ref() != Some(&content) {
            std::fs::write(path, content)?;
        }
    }
    Ok(())
}

const SCHEMA: &str = "org.gnome.shell";
const ENABLED: &str = "enabled-extensions";

/// The GVariant list with our extension; `None` when it is in there already.
fn with_extension(list: &str) -> Option<String> {
    if list.contains(UUID) {
        return None;
    }
    let inner = list
        .split_once('[')
        .and_then(|(_, rest)| rest.rsplit_once(']'))
        .map_or("", |(inner, _)| inner.trim());
    let comma = if inner.is_empty() { "" } else { ", " };
    Some(format!("[{inner}{comma}'{UUID}']"))
}

/// The tool of the system, not the GSettings linked into this process: inside an AppImage that one
/// cannot reach the user's settings.
async fn gsettings(args: &[&str]) -> Result<String, String> {
    let mut command = crate::platform::system_command("gsettings");
    command.args(args);
    let output = tauri::async_runtime::spawn_blocking(move || command.output())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("gsettings: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(format!(
            "gsettings: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_extension_to_the_list_once() {
        let one = format!("['{UUID}']");
        assert_eq!(with_extension("@as []"), Some(one.clone()));
        assert_eq!(with_extension(&one), None);
        assert_eq!(
            with_extension("['a@b', 'c@d']"),
            Some(format!("['a@b', 'c@d', '{UUID}']"))
        );
    }

    /// Installs into the home of whoever runs it.
    #[tokio::test]
    #[ignore = "needs a GNOME session"]
    async fn install_in_this_session() {
        println!("before: {:?}", helper().await);
        println!("install: {:?}", install_helper().await);
    }

    #[test]
    fn writes_the_form_the_shell_can_load() {
        let [(_, metadata), (_, code)] = files("42.9");
        assert!(metadata.contains("\"42\"") && !metadata.contains("\"45\""));
        assert!(code.contains("imports.gi") && code.contains("class Foreground"));
        for version in ["45.0", "49.2", "61.alpha"] {
            let [(_, metadata), (_, code)] = files(version);
            let major = version.split('.').next().unwrap();
            assert!(metadata.contains(&format!("\"{major}\"")), "{metadata}");
            assert!(code.contains("import Gio from") && code.contains("class Foreground"));
        }
    }
}
