//! Single source of truth for all zerorgb filesystem directories and files.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Single source of truth for all zerorgb filesystem directories and files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPaths {
    /// Holds `config.json` (and fallback `secrets.json` if `secrets_dir` == `config_dir`).
    pub config_dir: PathBuf,
    /// Persistent app data root (canvases, designs, store metadata).
    /// Equals `config_dir` by default on Windows and Linux to match existing layout.
    pub data_dir: PathBuf,
    /// User/store-installed plugins (`<data_dir>/plugins`).
    pub plugins_dir: PathBuf,
    /// Installed/custom HTML widgets (`<data_dir>/widgets`).
    pub widgets_dir: PathBuf,
    /// Installed/imported screen design packages (`<data_dir>/designs`).
    pub designs_dir: PathBuf,
    /// Saved canvases and uploaded/picked media assets (`<data_dir>/canvases`).
    pub canvases_dir: PathBuf,
    /// Plugin store cache, `installed.json`, `settings.json` (`<data_dir>/store`).
    pub store_dir: PathBuf,
    /// User locale overrides (`<config_dir>/locales`).
    pub locales_dir: PathBuf,
    /// Runtime persisted device user-layer state (`<state_dir>/state.json`).
    pub state_dir: PathBuf,
    /// Rotating log files (`<log_dir>/zerorgb.log.<date>`).
    pub log_dir: PathBuf,
    /// Transcoded H.264 clip cache and transient caches (`<cache_dir>/h264`).
    pub cache_dir: PathBuf,
    /// Optional downloaded helper binaries such as `zerorgb-html-renderer`.
    pub bin_dir: PathBuf,
    /// Dedicated directory for 0600 file-based secret fallback (default: `config_dir`).
    pub secrets_dir: PathBuf,
    /// Optional debug frame-dump directory (`<config_dir>/dump-frames`).
    pub dump_frames_dir: PathBuf,
}

impl AppPaths {
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    pub fn state_file(&self) -> PathBuf {
        self.state_dir.join("state.json")
    }

    pub fn canvas_assets_dir(&self) -> PathBuf {
        self.canvases_dir.join("assets")
    }

    pub fn h264_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("h264")
    }

    pub fn secrets_file(&self) -> PathBuf {
        self.secrets_dir.join("secrets.json")
    }

    pub fn screencast_tokens_file(&self) -> PathBuf {
        self.state_dir.join("screencast.json")
    }

    /// Reproduces today's default paths on Windows (`%APPDATA%\zerorgb`, `%LOCALAPPDATA%\zerorgb\bin`)
    /// and Linux (`$XDG_CONFIG_HOME/zerorgb`, `$XDG_DATA_HOME/zerorgb/bin`).
    pub fn default_for_user() -> Self {
        let base = directories::BaseDirs::new();
        let root = base.as_ref().map_or_else(
            || PathBuf::from("zerorgb-data"),
            |b| b.config_dir().join("zerorgb"),
        );
        let bin_dir = base.as_ref().map_or_else(
            || root.join("bin"),
            |b| b.data_local_dir().join("zerorgb").join("bin"),
        );
        Self::from_root_with_bin(root, bin_dir)
    }

    /// Places every mutable directory under `root` so `--config-dir <dir>` isolates all state.
    pub fn with_config_dir(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let bin_dir = root.join("bin");
        Self::from_root_with_bin(root, bin_dir)
    }

    fn from_root_with_bin(root: PathBuf, bin_dir: PathBuf) -> Self {
        Self {
            plugins_dir: root.join("plugins"),
            widgets_dir: root.join("widgets"),
            designs_dir: root.join("designs"),
            canvases_dir: root.join("canvases"),
            store_dir: root.join("store"),
            locales_dir: root.join("locales"),
            state_dir: root.clone(),
            log_dir: root.join("logs"),
            cache_dir: root.join("cache"),
            secrets_dir: root.clone(),
            dump_frames_dir: root.join("dump-frames"),
            data_dir: root.clone(),
            config_dir: root,
            bin_dir,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_config_dir_isolates_all_paths() {
        let root = PathBuf::from("custom-root");
        let p = AppPaths::with_config_dir(&root);
        assert_eq!(p.config_dir, root);
        assert_eq!(p.data_dir, root);
        assert_eq!(p.state_dir, root);
        assert_eq!(p.secrets_dir, root);
        assert_eq!(p.plugins_dir, root.join("plugins"));
        assert_eq!(p.widgets_dir, root.join("widgets"));
        assert_eq!(p.designs_dir, root.join("designs"));
        assert_eq!(p.canvases_dir, root.join("canvases"));
        assert_eq!(p.store_dir, root.join("store"));
        assert_eq!(p.locales_dir, root.join("locales"));
        assert_eq!(p.log_dir, root.join("logs"));
        assert_eq!(p.cache_dir, root.join("cache"));
        assert_eq!(p.bin_dir, root.join("bin"));
        assert_eq!(p.dump_frames_dir, root.join("dump-frames"));
        assert_eq!(p.config_file(), root.join("config.json"));
        assert_eq!(p.state_file(), root.join("state.json"));
        assert_eq!(p.canvas_assets_dir(), root.join("canvases").join("assets"));
        assert_eq!(p.h264_cache_dir(), root.join("cache").join("h264"));
        assert_eq!(p.secrets_file(), root.join("secrets.json"));
        assert_eq!(p.screencast_tokens_file(), root.join("screencast.json"));
    }

    #[test]
    fn default_for_user_matches_base_dirs_layout() {
        let p = AppPaths::default_for_user();
        let base = directories::BaseDirs::new().expect("BaseDirs");
        let expected_root = base.config_dir().join("zerorgb");
        assert_eq!(p.config_dir, expected_root);
        assert_eq!(p.data_dir, expected_root);
        assert_eq!(p.plugins_dir, expected_root.join("plugins"));
        assert_eq!(p.widgets_dir, expected_root.join("widgets"));
        assert_eq!(p.designs_dir, expected_root.join("designs"));
        assert_eq!(p.canvases_dir, expected_root.join("canvases"));
        assert_eq!(p.store_dir, expected_root.join("store"));
        assert_eq!(p.locales_dir, expected_root.join("locales"));
        assert_eq!(p.log_dir, expected_root.join("logs"));
        assert_eq!(p.cache_dir, expected_root.join("cache"));
        assert_eq!(p.dump_frames_dir, expected_root.join("dump-frames"));
        assert_eq!(p.bin_dir, base.data_local_dir().join("zerorgb").join("bin"));
    }
}
