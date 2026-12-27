//! Deletes files that an earlier run could not delete itself.

use std::path::Path;
use std::time::Duration;

/// Leftovers in the temp directory are deleted this long after the start: the installer that
/// started this daemon after an update may still be open.
const TEMP_DELAY: Duration = Duration::from_secs(90);

/// Clean up in the background. `store_dir` must belong to this daemon alone.
pub fn remove_in_background(store_dir: &Path) {
    // Unpacked packages of an installation that was interrupted.
    let _ = std::fs::remove_dir_all(store_dir.join("tmp"));
    tokio::spawn(async {
        tokio::time::sleep(TEMP_DELAY).await;
        let _ = tokio::task::spawn_blocking(|| {
            remove_from_temp(&std::env::temp_dir(), Duration::from_secs(60));
        })
        .await;
    });
}

/// Installers that the app downloaded: its own updates (tauri-plugin-updater keeps the folder) and
/// PawnIO.
fn is_downloaded_installer(name: &str) -> bool {
    name.starts_with("zerorgb-PawnIO_setup-")
        || (name.starts_with("zerorgb-") && name.contains("-updater-"))
}

/// `min_age` spares an installer that is just about to be started.
fn remove_from_temp(temp: &Path, min_age: Duration) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        if !is_downloaded_installer(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let age = meta.modified().ok().and_then(|t| t.elapsed().ok());
        if age.is_none_or(|a| a < min_age) {
            continue;
        }
        let path = entry.path();
        let result = if meta.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match result {
            Ok(()) => tracing::info!("deleted old installer {}", path.display()),
            Err(e) => tracing::debug!("cannot delete {}: {e}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_downloaded_installers() {
        let temp = tempfile::tempdir().unwrap();
        let update = temp.path().join("zerorgb-0.3.3-updater-AbC123");
        let pawnio = temp.path().join("zerorgb-PawnIO_setup-2.0.1.exe");
        let other_dir = temp.path().join("other-0.3.3-updater-AbC123");
        let other_file = temp.path().join("zerorgb-notes.txt");
        std::fs::create_dir(&update).unwrap();
        std::fs::write(update.join("zerorgb-0.3.3-installer.exe"), b"x").unwrap();
        std::fs::write(&pawnio, b"x").unwrap();
        std::fs::create_dir(&other_dir).unwrap();
        std::fs::write(&other_file, b"x").unwrap();

        remove_from_temp(temp.path(), Duration::from_secs(60));
        assert!(update.exists() && pawnio.exists());

        remove_from_temp(temp.path(), Duration::ZERO);
        assert!(!update.exists() && !pawnio.exists());
        assert!(other_dir.exists() && other_file.exists());
    }
}
