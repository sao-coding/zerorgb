//! The store itself: fetch + cache the index, install / uninstall, updates, views for the UI.

use crate::error::StoreError;
use crate::index::{self, is_newer, Index, IndexEntry};
use crate::install::{self, InstalledFile, InstalledRecord};
use crate::recommend::{matching_devices, DeviceHint};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zerorgb_core::transport::TransportInfo;

const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SIG_BYTES: u64 = 16 * 1024;
const MAX_ZIP_BYTES: u64 = 32 * 1024 * 1024;

/// HTTP GET with a size cap. A trait so tests (and nothing else) can stand in for the network.
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, StoreError>;
}

pub struct HttpFetch {
    agent: ureq::Agent,
}

impl HttpFetch {
    pub fn new() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(concat!("zerorgb-store/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self { agent }
    }
}

impl Default for HttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetch for HttpFetch {
    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, StoreError> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(StoreError::Network(format!("unsupported URL: {url}")));
        }
        let mut resp = self
            .agent
            .get(url)
            .call()
            .map_err(|e| StoreError::Network(e.to_string()))?;
        resp.body_mut()
            .with_config()
            .limit(max_bytes)
            .read_to_vec()
            .map_err(|e| StoreError::Network(e.to_string()))
    }
}

#[derive(Debug, Clone)]
pub struct StoreConfig {
    /// `%APPDATA%\zerorgb`.
    pub data_dir: PathBuf,
    /// `<exe dir>/plugins` (bundled plugins; never touched by the store).
    pub exe_plugins_dir: Option<PathBuf>,
    pub pubkey: String,
    pub app_version: String,
    /// Plugin API version the host speaks (`zerorgb_plugin_host::HOST_API_VERSION`).
    pub supported_api: String,
}

impl StoreConfig {
    /// Same data dir as the runtime (`RuntimeConfig::from_env`).
    pub fn from_env(app_version: &str, supported_api: &str) -> Self {
        let data_dir = directories::BaseDirs::new().map_or_else(
            || PathBuf::from("zerorgb-data"),
            |b| b.config_dir().join("zerorgb"),
        );
        let exe_plugins_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("plugins")));
        Self {
            data_dir,
            exe_plugins_dir,
            pubkey: crate::INDEX_PUBKEY.to_owned(),
            app_version: app_version.to_owned(),
            supported_api: supported_api.to_owned(),
        }
    }
    pub fn store_dir(&self) -> PathBuf {
        self.data_dir.join("store")
    }
    pub fn plugins_dir(&self) -> PathBuf {
        self.data_dir.join("plugins")
    }
    fn tmp_dir(&self) -> PathBuf {
        self.store_dir().join("tmp")
    }
    fn cache_index(&self) -> PathBuf {
        self.store_dir().join("index.json")
    }
    fn cache_sig(&self) -> PathBuf {
        self.store_dir().join("index.json.minisig")
    }
    fn installed_path(&self) -> PathBuf {
        self.store_dir().join("installed.json")
    }
    fn settings_path(&self) -> PathBuf {
        self.store_dir().join("settings.json")
    }
}

/// User settings persisted in `store/settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreSettings {
    #[serde(default = "yes")]
    pub check_updates_on_startup: bool,
    /// Advanced: custom index URL (`None` = [`crate::DEFAULT_INDEX_URL`]).
    #[serde(default)]
    pub index_url: Option<String>,
    /// Check for a new app version on startup.
    #[serde(default = "yes")]
    pub auto_check_app_updates: bool,
}

fn yes() -> bool {
    true
}

impl Default for StoreSettings {
    fn default() -> Self {
        Self {
            check_updates_on_startup: true,
            index_url: None,
            auto_check_app_updates: true,
        }
    }
}

/// Where a loaded plugin comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Shipped beside the executable.
    Bundled,
    /// Installed by the store (recorded in `installed.json`).
    Store,
    /// Anything else (hand-copied into AppData, `ZERORGB_PLUGIN_DIRS`).
    Local,
}

/// A plugin the runtime has loaded (input of updates / views).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedPlugin {
    pub id: String,
    pub version: String,
    pub path: String,
    /// Loaded fine.
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledView {
    pub id: String,
    pub version: String,
    pub source: Source,
    pub path: String,
    pub error: bool,
    /// Only plugins in AppData installed by the store can be removed.
    pub can_uninstall: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Compat {
    Ok,
    AppTooOld { min_app_version: String },
    ApiUnsupported { api: String },
}

pub fn compat(entry: &IndexEntry, app_version: &str, supported_api: &str) -> Compat {
    if entry.api != supported_api {
        return Compat::ApiUnsupported {
            api: entry.api.clone(),
        };
    }
    if is_newer(&entry.min_app_version, app_version) {
        return Compat::AppTooOld {
            min_app_version: entry.min_app_version.clone(),
        };
    }
    Compat::Ok
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntryView {
    #[serde(flatten)]
    pub entry: IndexEntry,
    pub installed_version: Option<String>,
    /// Installed but the runtime could not load it (treated like "not installed" for
    /// recommendations).
    pub broken: bool,
    pub update_available: bool,
    pub compat: Compat,
    pub matched_devices: Vec<DeviceHint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recommendation {
    pub entry: EntryView,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub id: String,
    pub name: String,
    pub installed_version: String,
    pub available_version: String,
    pub compat: Compat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexView {
    pub generated_at: String,
    pub fetched_from_cache: bool,
    /// Why the network refresh failed, when `fetched_from_cache`.
    pub refresh_error: Option<String>,
    pub entries: Vec<EntryView>,
    pub recommendations: Vec<Recommendation>,
    pub updates: Vec<UpdateInfo>,
}

pub struct Store {
    cfg: StoreConfig,
    fetch: Box<dyn Fetch>,
}

/// Result of [`Store::refresh`].
pub struct Loaded {
    pub index: Index,
    pub from_cache: bool,
    pub error: Option<String>,
}

impl Store {
    pub fn new(cfg: StoreConfig) -> Self {
        Self::with_fetch(cfg, Box::new(HttpFetch::new()))
    }

    pub fn with_fetch(cfg: StoreConfig, fetch: Box<dyn Fetch>) -> Self {
        Self { cfg, fetch }
    }

    pub fn config(&self) -> &StoreConfig {
        &self.cfg
    }

    /// False while the embedded index key is the placeholder.
    pub fn is_configured(&self) -> bool {
        let k = self.cfg.pubkey.trim();
        !k.is_empty() && k != crate::PUBKEY_PLACEHOLDER
    }

    fn check_configured(&self) -> Result<(), StoreError> {
        if self.is_configured() {
            Ok(())
        } else {
            Err(StoreError::NotConfigured)
        }
    }

    // ---- settings ----------------------------------------------------------------------

    pub fn settings(&self) -> StoreSettings {
        std::fs::read(self.cfg.settings_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, s: &StoreSettings) -> Result<(), StoreError> {
        if let Some(url) = &s.index_url {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(StoreError::Network(format!("unsupported URL: {url}")));
            }
        }
        install::write_atomic(
            &self.cfg.settings_path(),
            &serde_json::to_vec_pretty(s).expect("serializes"),
        )
    }

    pub fn index_url(&self) -> String {
        self.settings()
            .index_url
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| crate::DEFAULT_INDEX_URL.to_owned())
    }

    // ---- index -------------------------------------------------------------------------

    /// The cached index, verified again against its signature file.
    pub fn cached_index(&self) -> Option<Index> {
        let bytes = std::fs::read(self.cfg.cache_index()).ok()?;
        let sig = std::fs::read_to_string(self.cfg.cache_sig()).ok()?;
        index::verify_and_parse(&self.cfg.pubkey, &bytes, &sig).ok()
    }

    /// Fetch + verify the index and cache it. When the network (or the signature) fails and a
    /// verified cache exists, the cache is returned together with the error.
    pub fn refresh(&self) -> Result<Loaded, StoreError> {
        self.check_configured()?;
        match self.fetch_verified() {
            Ok((index, bytes, sig)) => {
                if let Err(e) = install::write_atomic(&self.cfg.cache_index(), &bytes)
                    .and_then(|()| install::write_atomic(&self.cfg.cache_sig(), sig.as_bytes()))
                {
                    tracing::warn!("cannot cache the plugin index: {e}");
                }
                Ok(Loaded {
                    index,
                    from_cache: false,
                    error: None,
                })
            }
            Err(e) => match self.cached_index() {
                Some(index) => Ok(Loaded {
                    index,
                    from_cache: true,
                    error: Some(e.to_string()),
                }),
                None => Err(e),
            },
        }
    }

    fn fetch_verified(&self) -> Result<(Index, Vec<u8>, String), StoreError> {
        let url = self.index_url();
        let bytes = self.fetch.get(&url, MAX_INDEX_BYTES)?;
        let sig_bytes = self
            .fetch
            .get(&format!("{url}.minisig"), MAX_SIG_BYTES)
            .map_err(|e| StoreError::Signature(format!("cannot fetch the signature: {e}")))?;
        let sig = String::from_utf8(sig_bytes)
            .map_err(|_| StoreError::Signature("signature is not text".into()))?;
        let index = index::verify_and_parse(&self.cfg.pubkey, &bytes, &sig)?;
        Ok((index, bytes, sig))
    }

    /// The index to work with offline: cache only, never the network.
    pub fn index_or_cache(&self) -> Result<Index, StoreError> {
        self.check_configured()?;
        self.cached_index()
            .ok_or_else(|| StoreError::NotFound("no cached plugin index (refresh first)".into()))
    }

    // ---- installed ---------------------------------------------------------------------

    pub fn records(&self) -> Vec<InstalledRecord> {
        InstalledFile::load(&self.cfg.installed_path()).plugins
    }

    pub fn source_of(&self, path: &str, id: &str, records: &[InstalledRecord]) -> Source {
        let p = Path::new(path);
        if p.starts_with(self.cfg.plugins_dir()) {
            if records.iter().any(|r| r.id == id) {
                Source::Store
            } else {
                Source::Local
            }
        } else if self
            .cfg
            .exe_plugins_dir
            .as_ref()
            .is_some_and(|d| p.starts_with(d))
        {
            Source::Bundled
        } else {
            Source::Local
        }
    }

    pub fn installed_views(&self, loaded: &[LoadedPlugin]) -> Vec<InstalledView> {
        let records = self.records();
        loaded
            .iter()
            .map(|l| {
                let source = self.source_of(&l.path, &l.id, &records);
                InstalledView {
                    id: l.id.clone(),
                    version: l.version.clone(),
                    source,
                    path: l.path.clone(),
                    error: !l.ok,
                    can_uninstall: source == Source::Store,
                }
            })
            .collect()
    }

    // ---- views -------------------------------------------------------------------------

    pub fn view(
        &self,
        loaded_index: &Loaded,
        loaded: &[LoadedPlugin],
        present: &[TransportInfo],
    ) -> IndexView {
        let entries = entry_views(
            &loaded_index.index,
            loaded,
            present,
            &self.cfg.app_version,
            &self.cfg.supported_api,
        );
        IndexView {
            generated_at: loaded_index.index.generated_at.clone(),
            fetched_from_cache: loaded_index.from_cache,
            refresh_error: loaded_index.error.clone(),
            recommendations: recommendations(&entries),
            updates: updates(&entries),
            entries,
        }
    }

    // ---- install / uninstall -----------------------------------------------------------

    /// Download and install `id` at the version of the cached index.
    pub fn install(&self, id: &str) -> Result<InstalledRecord, StoreError> {
        let index = self.index_or_cache()?;
        let entry = index
            .plugins
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| StoreError::NotFound(id.to_owned()))?;
        match compat(entry, &self.cfg.app_version, &self.cfg.supported_api) {
            Compat::Ok => {}
            Compat::AppTooOld { min_app_version } => {
                return Err(StoreError::Incompatible(format!(
                    "needs zerorgb {min_app_version} or newer"
                )))
            }
            Compat::ApiUnsupported { api } => {
                return Err(StoreError::Incompatible(format!(
                    "plugin API {api} is not supported by this app"
                )))
            }
        }
        if entry.size > MAX_ZIP_BYTES {
            return Err(StoreError::Package("package too large".into()));
        }
        let bytes = self.fetch.get(&entry.url, entry.size.saturating_add(1))?;
        self.install_bytes(entry, &bytes)
    }

    /// Verify, extract and install already downloaded package bytes, and record the install.
    pub fn install_bytes(
        &self,
        entry: &IndexEntry,
        bytes: &[u8],
    ) -> Result<InstalledRecord, StoreError> {
        install::install_package(
            entry,
            bytes,
            &self.cfg.plugins_dir(),
            &self.cfg.tmp_dir(),
            &self.cfg.supported_api,
        )?;
        let record = InstalledRecord {
            id: entry.id.clone(),
            version: entry.version.clone(),
            source: "store".into(),
            installed_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        };
        let path = self.cfg.installed_path();
        let mut file = InstalledFile::load(&path);
        file.plugins.retain(|r| r.id != entry.id);
        file.plugins.push(record.clone());
        file.plugins.sort_by(|a, b| a.id.cmp(&b.id));
        file.save(&path)?;
        Ok(record)
    }

    /// Remove a store-installed plugin. Bundled plugins (exe dir) are never touched.
    pub fn uninstall(&self, id: &str) -> Result<(), StoreError> {
        install::uninstall_package(&self.cfg.plugins_dir(), id)?;
        let path = self.cfg.installed_path();
        let mut file = InstalledFile::load(&path);
        file.plugins.retain(|r| r.id != id);
        file.save(&path)
    }
}

/// Entry views: installed version, update flag, compatibility, matched present devices.
pub fn entry_views(
    index: &Index,
    loaded: &[LoadedPlugin],
    present: &[TransportInfo],
    app_version: &str,
    supported_api: &str,
) -> Vec<EntryView> {
    index
        .plugins
        .iter()
        .map(|e| {
            // The runtime keeps one plugin per id (later dirs override); `loaded` is that list.
            let installed = loaded.iter().find(|l| l.id == e.id);
            EntryView {
                installed_version: installed.map(|l| l.version.clone()),
                broken: installed.is_some_and(|l| !l.ok),
                update_available: installed.is_some_and(|l| is_newer(&e.version, &l.version)),
                compat: compat(e, app_version, supported_api),
                matched_devices: matching_devices(e, present),
                entry: e.clone(),
            }
        })
        .collect()
}

/// Plugins whose devices are plugged in but that are not installed or not working. Never
/// installs anything.
pub fn recommendations(views: &[EntryView]) -> Vec<Recommendation> {
    views
        .iter()
        .filter(|v| !v.matched_devices.is_empty())
        .filter(|v| v.compat == Compat::Ok)
        .filter(|v| v.installed_version.is_none() || v.broken)
        .cloned()
        .map(|entry| Recommendation { entry })
        .collect()
}

pub fn updates(views: &[EntryView]) -> Vec<UpdateInfo> {
    views
        .iter()
        .filter(|v| v.update_available && v.compat == Compat::Ok)
        .map(|v| UpdateInfo {
            id: v.entry.id.clone(),
            name: v.entry.name.clone(),
            installed_version: v.installed_version.clone().unwrap_or_default(),
            available_version: v.entry.version.clone(),
            compat: v.compat.clone(),
        })
        .collect()
}
