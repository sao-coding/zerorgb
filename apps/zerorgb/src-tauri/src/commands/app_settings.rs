//! Desktop-only helpers for opening the config dir and merging UI + daemon capabilities.

use tauri::State;
use zerorgb_api::{ApiError, PlatformCapabilities};

use crate::error::internal_key;
use crate::state::AppState;

/// Open the daemon's config directory in the system file manager (created first if missing).
#[tauri::command]
pub async fn open_config_dir(state: State<'_, AppState>) -> Result<(), ApiError> {
    let dir = state.daemon.paths().await?.config_dir;
    std::fs::create_dir_all(&dir).map_err(|e| {
        internal_key(
            "errors.settings.createDirFailed",
            format!("cannot create {}: {e}", dir.display()),
        )
        .with_param("path", dir.display().to_string())
        .with_param("detail", e.to_string())
    })?;
    crate::platform::open_folder(&dir).map_err(|e| {
        internal_key(
            "errors.settings.openDirFailed",
            format!("cannot open {}: {e}", dir.display()),
        )
        .with_param("path", dir.display().to_string())
        .with_param("detail", e.to_string())
    })?;
    Ok(())
}

/// Merge daemon-reported session capabilities with UI-side desktop capabilities.
pub fn merge_capabilities(
    daemon: Option<PlatformCapabilities>,
    ui: PlatformCapabilities,
) -> PlatformCapabilities {
    match daemon {
        Some(d) => PlatformCapabilities {
            elevation: d.elevation,
            pawnio: d.pawnio,
            foreground_helper: d.foreground_helper,
            autostart: ui.autostart,
            auto_profile: d.auto_profile,
            app_update: ui.app_update,
            region_picker: ui.region_picker,
            local_file_dialogs: ui.local_file_dialogs,
            open_local_folders: ui.open_local_folders,
            tray: d.tray,
            screen_capture: d.screen_capture,
            audio_capture: d.audio_capture,
            video_transcode: d.video_transcode,
            display_power_watch: d.display_power_watch,
            session_lock_watch: d.session_lock_watch,
        },
        None => ui,
    }
}

/// What this operating system and daemon offer; the UI leaves out the rest.
#[tauri::command]
pub async fn get_platform_capabilities(
    state: State<'_, AppState>,
) -> Result<PlatformCapabilities, ApiError> {
    let daemon = state
        .daemon
        .call("get_platform_capabilities", serde_json::json!({}))
        .await
        .ok()
        .and_then(|v| serde_json::from_value::<PlatformCapabilities>(v).ok());
    Ok(merge_capabilities(daemon, crate::platform::CAPABILITIES))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_daemon_and_ui_capabilities() {
        let daemon = PlatformCapabilities {
            elevation: true,
            pawnio: true,
            auto_profile: true,
            tray: true,
            screen_capture: true,
            audio_capture: true,
            video_transcode: true,
            display_power_watch: true,
            session_lock_watch: true,
            ..PlatformCapabilities::default()
        };
        let ui = PlatformCapabilities {
            autostart: true,
            app_update: true,
            region_picker: true,
            local_file_dialogs: true,
            open_local_folders: true,
            ..PlatformCapabilities::default()
        };
        let merged = merge_capabilities(Some(daemon), ui);
        assert!(merged.elevation);
        assert!(merged.pawnio);
        assert!(merged.autostart);
        assert!(merged.app_update);
        assert!(merged.region_picker);
        assert!(merged.local_file_dialogs);
        assert!(merged.open_local_folders);
        assert!(merged.tray);
        assert!(merged.screen_capture);
        assert!(merged.session_lock_watch);

        // Falls back to UI caps when daemon is unreachable.
        let fallback = merge_capabilities(None, ui);
        assert!(!fallback.elevation);
        assert!(fallback.autostart);
        assert!(fallback.app_update);
    }
}
