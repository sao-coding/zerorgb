//! Plugin store commands (docs/plugin-store.md, docs/api.md "UI commands"). They do network and
//! disk IO, so they live in the app and not on the `ControlPlane`; every one runs on a blocking
//! thread. After install / uninstall the runtime reloads its plugins so devices appear without a
//! restart.

use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::State;
use zerorgb_api::{ApiError, Command, ControlPlane, Origin, Query, Response};
use zerorgb_runtime::Runtime;
use zerorgb_store::{
    ErrorKind, IndexView, InstallDesignOutcome, InstalledRecord, InstalledView, Loaded,
    LoadedPlugin, Recommendation, Store, StoreError, StoreSettings, UpdateInfo,
};

use crate::state::AppState;

/// Managed state: the store shared by the commands and the startup check.
pub struct StoreState(pub Arc<Store>);

/// Error returned to the UI: a stable `kind` it translates, plus the English detail.
#[derive(Debug, Serialize)]
pub struct CmdError {
    pub kind: String,
    pub message: String,
}

impl CmdError {
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
}

impl From<StoreError> for CmdError {
    fn from(e: StoreError) -> Self {
        let kind = match e.kind() {
            ErrorKind::NotConfigured => "not_configured",
            ErrorKind::Network => "network",
            ErrorKind::Signature => "signature",
            ErrorKind::Index => "index",
            ErrorKind::Package => "package",
            ErrorKind::Checksum => "checksum",
            ErrorKind::Incompatible => "incompatible",
            ErrorKind::NotFound => "not_found",
            ErrorKind::Io => "io",
        };
        CmdError::new(kind, e.to_string())
    }
}

impl From<ApiError> for CmdError {
    fn from(e: ApiError) -> Self {
        CmdError::new("runtime", e.message)
    }
}

type CmdResult<T> = Result<T, CmdError>;

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CmdError::new("internal", e.to_string()))?
}

/// Plugins the runtime has loaded, one per id (the later plugin dir wins, as in the runtime).
pub fn loaded_plugins(rt: &Runtime) -> Result<Vec<LoadedPlugin>, ApiError> {
    let Response::Plugins(list) = rt.query(Query::Plugins)? else {
        return Ok(Vec::new());
    };
    let mut out: Vec<LoadedPlugin> = Vec::new();
    for p in list {
        let lp = LoadedPlugin {
            id: p.id,
            version: p.version,
            path: p.path,
            ok: p.error.is_none(),
        };
        match out.iter_mut().find(|o| o.id == lp.id) {
            Some(slot) => *slot = lp,
            None => out.push(lp),
        }
    }
    Ok(out)
}

fn view_of(store: &Store, rt: &Runtime, loaded: &Loaded) -> CmdResult<IndexView> {
    Ok(store.view(loaded, &loaded_plugins(rt)?, &rt.present_endpoints()))
}

/// Cached index as a `Loaded` (no network).
fn cached(store: &Store) -> Result<Loaded, StoreError> {
    Ok(Loaded {
        index: store.index_or_cache()?,
        from_cache: true,
        error: None,
    })
}

/// Ask the runtime to reload its plugins and wait (up to 5 s) until `done` holds for the loaded
/// list, so the UI refreshes against the new state.
fn reload_and_wait(rt: &Runtime, done: impl Fn(&[LoadedPlugin]) -> bool) -> CmdResult<()> {
    rt.execute(Command::ReloadPlugins, Origin::Ui)?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        if done(&loaded_plugins(rt)?) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// The store index with installed state, compatibility, matched devices, recommendations and
/// updates. `refresh = true` fetches and verifies a fresh index (falling back to the verified
/// cache offline); `false` uses the cache only (error kind `not_found` when there is none).
#[tauri::command]
pub async fn store_index(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
    refresh: bool,
) -> CmdResult<IndexView> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || {
        let loaded = if refresh {
            store.refresh()?
        } else {
            cached(&store)?
        };
        view_of(&store, &rt, &loaded)
    })
    .await
}

/// Plugins with a newer, compatible version in the cached index.
#[tauri::command]
pub async fn store_updates(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
) -> CmdResult<Vec<UpdateInfo>> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || match cached(&store) {
        Ok(loaded) => Ok(view_of(&store, &rt, &loaded)?.updates),
        Err(StoreError::NotFound(_) | StoreError::NotConfigured) => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    })
    .await
}

/// Plugged-in devices that a store plugin would drive but that have no working plugin. Never
/// installs anything.
#[tauri::command]
pub async fn store_recommendations(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
) -> CmdResult<Vec<Recommendation>> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || match cached(&store) {
        Ok(loaded) => Ok(view_of(&store, &rt, &loaded)?.recommendations),
        Err(StoreError::NotFound(_) | StoreError::NotConfigured) => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    })
    .await
}

/// Download, verify and install `id`, then reload plugins.
#[tauri::command]
pub async fn store_install(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
    id: String,
) -> CmdResult<InstalledRecord> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || {
        let record = store.install(&id)?;
        let (rid, ver) = (record.id.clone(), record.version.clone());
        reload_and_wait(&rt, |l| l.iter().any(|p| p.id == rid && p.version == ver))?;
        Ok(record)
    })
    .await
}

/// Remove a store-installed plugin (never a bundled one), then reload plugins.
#[tauri::command]
pub async fn store_uninstall(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
    id: String,
) -> CmdResult<()> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || {
        let removed = store.config().plugins_dir().join(&id);
        let removed = removed.to_string_lossy().into_owned();
        store.uninstall(&id)?;
        // Done when the removed copy is gone from the loaded list (a bundled plugin of the same
        // id may take over).
        reload_and_wait(&rt, |l| !l.iter().any(|p| p.path == removed))
    })
    .await
}

/// Every loaded plugin with where it came from and what may be done with it.
#[tauri::command]
pub async fn store_installed(
    state: State<'_, AppState>,
    store: State<'_, StoreState>,
) -> CmdResult<Vec<InstalledView>> {
    let rt = state.runtime()?.clone();
    let store = store.0.clone();
    blocking(move || Ok(store.installed_views(&loaded_plugins(&rt)?))).await
}

#[tauri::command]
pub fn store_get_settings(store: State<'_, StoreState>) -> StoreSettingsView {
    StoreSettingsView {
        settings: store.0.settings(),
        default_index_url: zerorgb_store::DEFAULT_INDEX_URL.to_owned(),
        configured: store.0.is_configured(),
    }
}

#[derive(Serialize)]
pub struct StoreSettingsView {
    #[serde(flatten)]
    pub settings: StoreSettings,
    pub default_index_url: String,
    /// False while the app embeds the placeholder index key (the store cannot verify anything).
    pub configured: bool,
}

#[tauri::command]
pub fn store_set_settings(store: State<'_, StoreState>, settings: StoreSettings) -> CmdResult<()> {
    store.0.save_settings(&settings)?;
    Ok(())
}

/// Download, verify and install a widget package into `%APPDATA%\zerorgb\widgets\<id>`.
#[tauri::command]
pub async fn store_install_widget(
    store: State<'_, StoreState>,
    id: String,
) -> CmdResult<InstalledRecord> {
    let store = store.0.clone();
    blocking(move || Ok(store.install_widget(&id)?)).await
}

/// Remove a store-installed widget (never local or built-in).
#[tauri::command]
pub async fn store_uninstall_widget(store: State<'_, StoreState>, id: String) -> CmdResult<()> {
    let store = store.0.clone();
    blocking(move || Ok(store.uninstall_widget(&id)?)).await
}

/// Download, verify and install a design package and all widget packages it needs.
#[tauri::command]
pub async fn store_install_design(
    store: State<'_, StoreState>,
    id: String,
) -> CmdResult<InstallDesignOutcome> {
    let store = store.0.clone();
    blocking(move || Ok(store.install_design(&id)?)).await
}

/// Remove a store-installed design (never local or built-in).
#[tauri::command]
pub async fn store_uninstall_design(store: State<'_, StoreState>, id: String) -> CmdResult<()> {
    let store = store.0.clone();
    blocking(move || Ok(store.uninstall_design(&id)?)).await
}
