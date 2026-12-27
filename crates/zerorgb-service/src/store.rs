//! GUI-free plugin/widget/design store orchestration and `StoreError` -> `ApiError` mapping.

use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zerorgb_api::{ApiError, Command, ControlPlane, ErrorCode, Origin, Query, Response};
use zerorgb_core::AppPaths;
use zerorgb_runtime::Runtime;
use zerorgb_store::{
    BuiltInPackage, ErrorKind, IndexView, InstallDesignOutcome, InstalledRecord, InstalledView,
    Loaded, LoadedPlugin, Recommendation, Store, StoreConfig, StoreError, StoreSettings,
    UpdateInfo,
};

use crate::error::Result;
use crate::events::StoreSummaryPayload;

/// Settings payload returned to front-ends alongside configuration status.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoreSettingsView {
    #[serde(flatten)]
    pub settings: StoreSettings,
    pub default_index_url: String,
    /// False while the app embeds the placeholder index key (the store cannot verify anything).
    pub configured: bool,
}

/// Convert a [`StoreError`] into a localized [`ApiError`] preserving `kind` as `errors.store.<kind>`.
pub fn store_error(err: StoreError) -> ApiError {
    let (code, key) = match err.kind() {
        ErrorKind::NotConfigured => (ErrorCode::Internal, "errors.store.not_configured"),
        ErrorKind::Network => (ErrorCode::Internal, "errors.store.network"),
        ErrorKind::Signature => (ErrorCode::InvalidArgument, "errors.store.signature"),
        ErrorKind::Index => (ErrorCode::InvalidArgument, "errors.store.index"),
        ErrorKind::Package => (ErrorCode::InvalidArgument, "errors.store.package"),
        ErrorKind::Checksum => (ErrorCode::InvalidArgument, "errors.store.checksum"),
        ErrorKind::Incompatible => (ErrorCode::InvalidArgument, "errors.store.incompatible"),
        ErrorKind::NotFound => (ErrorCode::NotFound, "errors.store.not_found"),
        ErrorKind::Io => (ErrorCode::Internal, "errors.store.io"),
    };
    let detail = err.to_string();
    ApiError::with_key(code, key, detail.clone()).with_param("detail", detail)
}

/// Open a [`Store`] configured from [`AppPaths`] with all built-in widgets and designs registered.
pub fn open_store(
    paths: &AppPaths,
    app_version: &str,
    supported_api: &str,
    exe_plugins_dir: Option<PathBuf>,
) -> Arc<Store> {
    let built_in_widgets = zerorgb_html::example_widgets()
        .into_iter()
        .filter_map(|w| {
            zerorgb_html::load_example_widget(w.id).map(|pkg| BuiltInPackage {
                id: pkg.manifest.id,
                version: pkg.manifest.version,
            })
        })
        .collect();
    let built_in_designs = crate::canvases::built_in_design_packages();
    Arc::new(Store::new(
        StoreConfig::from_paths(paths, app_version, supported_api)
            .with_exe_plugins_dir(exe_plugins_dir)
            .with_built_ins(built_in_widgets, built_in_designs),
    ))
}

/// Plugins the runtime has loaded, one per id (the later plugin dir wins, as in the runtime).
pub fn loaded_plugins(rt: &Runtime) -> Result<Vec<LoadedPlugin>> {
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

fn view_of(store: &Store, rt: &Runtime, loaded: &Loaded) -> Result<IndexView> {
    Ok(store.view(loaded, &loaded_plugins(rt)?, &rt.present_endpoints()))
}

fn cached(store: &Store) -> std::result::Result<Loaded, StoreError> {
    Ok(Loaded {
        index: store.index_or_cache()?,
        from_cache: true,
        error: None,
    })
}

/// Ask the runtime to reload its plugins and wait (up to 5 s) until `done` holds for the loaded
/// list, so callers refresh against the new state.
fn reload_and_wait(rt: &Runtime, done: impl Fn(&[LoadedPlugin]) -> bool) -> Result<()> {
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

/// Fetch or read the cached store index and compute the view against the runtime's loaded plugins
/// and connected devices.
pub fn store_index(store: &Store, rt: &Runtime, refresh: bool) -> Result<IndexView> {
    let loaded = if refresh {
        store.refresh().map_err(store_error)?
    } else {
        cached(store).map_err(store_error)?
    };
    view_of(store, rt, &loaded)
}

/// Plugins/widgets/designs with a newer, compatible version in the cached index.
pub fn store_updates(store: &Store, rt: &Runtime) -> Result<Vec<UpdateInfo>> {
    match cached(store) {
        Ok(loaded) => Ok(view_of(store, rt, &loaded)?.updates),
        Err(StoreError::NotFound(_) | StoreError::NotConfigured) => Ok(Vec::new()),
        Err(e) => Err(store_error(e)),
    }
}

/// Plugged-in devices that a store plugin would drive but that have no working plugin.
pub fn store_recommendations(store: &Store, rt: &Runtime) -> Result<Vec<Recommendation>> {
    match cached(store) {
        Ok(loaded) => Ok(view_of(store, rt, &loaded)?.recommendations),
        Err(StoreError::NotFound(_) | StoreError::NotConfigured) => Ok(Vec::new()),
        Err(e) => Err(store_error(e)),
    }
}

/// Download, verify, and install plugin `id`, then reload runtime plugins.
pub fn store_install(store: &Store, rt: &Runtime, id: &str) -> Result<InstalledRecord> {
    let record = store.install(id).map_err(store_error)?;
    let (rid, ver) = (record.id.clone(), record.version.clone());
    reload_and_wait(rt, |l| l.iter().any(|p| p.id == rid && p.version == ver))?;
    Ok(record)
}

/// Remove a store-installed plugin (never a bundled one), then reload runtime plugins.
pub fn store_uninstall(store: &Store, rt: &Runtime, id: &str) -> Result<()> {
    let removed = store.config().plugins_dir().join(id);
    let removed = removed.to_string_lossy().into_owned();
    store.uninstall(id).map_err(store_error)?;
    reload_and_wait(rt, |l| !l.iter().any(|p| p.path == removed))
}

/// Every loaded plugin with its origin classification and uninstall eligibility.
pub fn store_installed(store: &Store, rt: &Runtime) -> Result<Vec<InstalledView>> {
    Ok(store.installed_views(&loaded_plugins(rt)?))
}

pub fn store_get_settings(store: &Store) -> StoreSettingsView {
    StoreSettingsView {
        settings: store.settings(),
        default_index_url: zerorgb_store::DEFAULT_INDEX_URL.to_owned(),
        configured: store.is_configured(),
    }
}

pub fn store_set_settings(store: &Store, settings: &StoreSettings) -> Result<()> {
    store.save_settings(settings).map_err(store_error)
}

/// Download, verify, and install a widget package into `AppPaths::widgets_dir/<id>`.
pub fn store_install_widget(store: &Store, id: &str) -> Result<InstalledRecord> {
    store.install_widget(id).map_err(store_error)
}

/// Remove a store-installed widget (never local or built-in).
pub fn store_uninstall_widget(store: &Store, id: &str) -> Result<()> {
    store.uninstall_widget(id).map_err(store_error)
}

/// Download, verify, and install a design package and all widget packages it needs.
pub fn store_install_design(store: &Store, id: &str) -> Result<InstallDesignOutcome> {
    store.install_design(id).map_err(store_error)
}

/// Remove a store-installed design (never local or built-in).
pub fn store_uninstall_design(store: &Store, id: &str) -> Result<()> {
    store.uninstall_design(id).map_err(store_error)
}

/// Refresh the store index and return counts of available updates/recommendations if non-empty.
pub fn startup_store_summary(store: &Store, rt: &Runtime) -> Result<Option<StoreSummaryPayload>> {
    let loaded = store.refresh().map_err(store_error)?;
    let view = view_of(store, rt, &loaded)?;
    if view.updates.is_empty() && view.recommendations.is_empty() {
        return Ok(None);
    }
    Ok(Some(StoreSummaryPayload {
        updates: view.updates.len(),
        recommendations: view.recommendations.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerorgb_runtime::RuntimeConfig;

    #[test]
    fn store_error_maps_all_error_kinds_to_api_error() {
        let cases = [
            (
                StoreError::NotConfigured,
                ErrorCode::Internal,
                "errors.store.not_configured",
            ),
            (
                StoreError::Network("timeout".into()),
                ErrorCode::Internal,
                "errors.store.network",
            ),
            (
                StoreError::Signature("bad sig".into()),
                ErrorCode::InvalidArgument,
                "errors.store.signature",
            ),
            (
                StoreError::Index("bad json".into()),
                ErrorCode::InvalidArgument,
                "errors.store.index",
            ),
            (
                StoreError::Version("bad ver".into()),
                ErrorCode::InvalidArgument,
                "errors.store.index",
            ),
            (
                StoreError::Package("bad zip".into()),
                ErrorCode::InvalidArgument,
                "errors.store.package",
            ),
            (
                StoreError::Checksum("mismatch".into()),
                ErrorCode::InvalidArgument,
                "errors.store.checksum",
            ),
            (
                StoreError::Incompatible("too old".into()),
                ErrorCode::InvalidArgument,
                "errors.store.incompatible",
            ),
            (
                StoreError::NotFound("missing".into()),
                ErrorCode::NotFound,
                "errors.store.not_found",
            ),
            (
                StoreError::Io(std::io::Error::other("disk full")),
                ErrorCode::Internal,
                "errors.store.io",
            ),
        ];

        for (err, expected_code, expected_key) in cases {
            let expected_detail = err.to_string();
            let api = store_error(err);
            assert_eq!(api.code, expected_code);
            assert_eq!(api.key.as_deref(), Some(expected_key));
            assert_eq!(api.message, expected_detail);
            assert_eq!(
                api.params.as_ref().and_then(|p| p.get("detail")),
                Some(&expected_detail)
            );
        }
    }

    #[test]
    fn store_settings_round_trip_and_unconfigured_or_missing_cache_errors() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let store = open_store(&paths, "0.3.2", "1", None);

        let initial = store_get_settings(&store);
        assert!(initial.settings.check_updates_on_startup);
        assert_eq!(initial.configured, store.is_configured());

        let bad_settings = StoreSettings {
            check_updates_on_startup: true,
            index_url: Some("ftp://invalid.example".into()),
            auto_check_app_updates: false,
        };
        let err = store_set_settings(&store, &bad_settings).unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert_eq!(err.key.as_deref(), Some("errors.store.network"));

        let good_settings = StoreSettings {
            check_updates_on_startup: false,
            index_url: Some("https://example.invalid/index.json".into()),
            auto_check_app_updates: false,
        };
        store_set_settings(&store, &good_settings).unwrap();
        assert_eq!(store_get_settings(&store).settings, good_settings);

        let rt = Runtime::start_with(
            RuntimeConfig {
                plugin_dirs: vec![],
                state_path: paths.state_file(),
                enable_hidapi: false,
                enable_usb: false,
                enable_gpu_i2c: false,
                enable_smbus_ram: false,
                enable_serial: false,
                enable_virtual_demo: false,
                ..Default::default()
            },
            vec![],
            vec![],
            vec![],
            vec![],
        )
        .unwrap();

        // Configured store with no cached index -> errors.store.not_found
        let idx_err = store_index(&store, &rt, false).unwrap_err();
        assert_eq!(idx_err.code, ErrorCode::NotFound);
        assert_eq!(idx_err.key.as_deref(), Some("errors.store.not_found"));
        assert_eq!(store_updates(&store, &rt).unwrap(), Vec::new());
        assert_eq!(store_recommendations(&store, &rt).unwrap(), Vec::new());
        assert_eq!(store_installed(&store, &rt).unwrap(), Vec::new());

        // Placeholder pubkey -> errors.store.not_configured
        let mut unconfigured_cfg = StoreConfig::from_paths(&paths, "0.3.2", "1");
        unconfigured_cfg.pubkey = zerorgb_store::PUBKEY_PLACEHOLDER.to_owned();
        let unconfigured = Store::new(unconfigured_cfg);
        assert!(!store_get_settings(&unconfigured).configured);
        let unconf_err = store_index(&unconfigured, &rt, false).unwrap_err();
        assert_eq!(unconf_err.code, ErrorCode::Internal);
        assert_eq!(
            unconf_err.key.as_deref(),
            Some("errors.store.not_configured")
        );
        assert_eq!(store_updates(&unconfigured, &rt).unwrap(), Vec::new());
        assert_eq!(
            store_recommendations(&unconfigured, &rt).unwrap(),
            Vec::new()
        );

        let widget_err = store_uninstall_widget(&store, "nonexistent").unwrap_err();
        assert_eq!(widget_err.code, ErrorCode::NotFound);
        assert_eq!(widget_err.key.as_deref(), Some("errors.store.not_found"));

        let design_err = store_uninstall_design(&store, "nonexistent").unwrap_err();
        assert_eq!(design_err.code, ErrorCode::NotFound);
        assert_eq!(design_err.key.as_deref(), Some("errors.store.not_found"));

        rt.shutdown();
    }
}
