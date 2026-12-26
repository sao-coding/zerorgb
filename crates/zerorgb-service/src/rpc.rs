//! Transport-independent JSON-RPC dispatch table for daemon-side [`AppService`] methods.
//!
//! Covers every shared and platform-dependent daemon method (matching the Tauri command names),
//! leaving desktop-only UI commands (`open_config_dir`, `open_log_dir`, region picker, updater
//! install/download/check/info, admin/autostart/pawnio UI) and binary preview (`read_media_preview`)
//! in the desktop shell.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;
use std::sync::Arc;
use zerorgb_api::{ApiError, Command, ErrorCode, Origin, Query};
use zerorgb_core::display::{CanvasLayer, DisplayMode, FitMode};
use zerorgb_core::Rgb;
use zerorgb_html::WidgetManifest;
use zerorgb_store::StoreSettings;

use crate::canvases::{PreviewThumbnailRequest, SavedCanvasDesign};
use crate::html_widgets::HtmlPreviewRequest;
use crate::http_api::HttpConfig;
use crate::mqtt::MqttConfig;
use crate::openrgb::OpenRgbConfig;
use crate::profiles::Onboarding;
use crate::service::{AppService, AppSettings, AutoProfileConfig, DisplayPreviewRequest};

/// Empty parameter object for zero-argument RPC methods.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmptyParams {}

// ---- Runtime ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryParams {
    pub q: Query,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecuteParams {
    pub cmd: Command,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayPreviewParams {
    pub device: String,
    pub display: String,
    pub path: String,
    pub fit: FitMode,
    pub rotation: u16,
    #[serde(default)]
    pub mode: Option<DisplayMode>,
    #[serde(default, alias = "maxEdge")]
    pub max_edge: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadZoneColorsParams {
    pub device: String,
    pub zone: String,
}

// ---- Canvases & Designs ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCanvasAssetParams {
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveCanvasParams {
    pub design: SavedCanvasDesign,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameCanvasParams {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateCanvasParams {
    pub id: String,
    #[serde(alias = "newId")]
    pub new_id: String,
    #[serde(alias = "newName")]
    pub new_name: String,
    #[serde(alias = "updatedAt")]
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdParams {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportZipByIdParams {
    pub id: String,
    #[serde(alias = "zipPath")]
    pub zip_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportCanvasDataZipParams {
    pub design: SavedCanvasDesign,
    #[serde(alias = "zipPath")]
    pub zip_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZipPathParams {
    #[serde(alias = "zipPath")]
    pub zip_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyCanvasToScreenParams {
    pub device: String,
    pub display: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewWidgetSampleParams {
    pub layer: CanvasLayer,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewDesignThumbnailParams {
    pub width: u32,
    pub height: u32,
    pub round: bool,
    #[serde(alias = "backgroundColor")]
    pub background_color: Rgb,
    #[serde(default)]
    pub background: Option<String>,
    pub layers: Vec<CanvasLayer>,
    #[serde(default, alias = "maxEdge")]
    pub max_edge: Option<u32>,
}

// ---- Profiles & Config ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSaveParams {
    pub name: String,
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRenameParams {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathParams {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileExportParams {
    pub id: String,
    pub path: String,
}

// ---- i18n ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleTagParams {
    pub tag: String,
}

// ---- MQTT ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttConfigParams {
    pub config: MqttConfig,
}

// ---- HTTP API ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpConfigParams {
    pub config: HttpConfig,
}

// ---- OpenRGB ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRgbConfigParams {
    pub config: OpenRgbConfig,
}

// ---- Store ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreIndexParams {
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreSettingsParams {
    pub settings: StoreSettings,
}

// ---- App Settings, Onboarding, Auto-Profile, App Update Skip ----

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetOnboardingParams {
    #[serde(default)]
    pub minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetOnboardingParams {
    pub onboarding: Onboarding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAppSettingsParams {
    pub settings: AppSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAutoProfileConfigParams {
    pub config: AutoProfileConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppUpdateSkipParams {
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnabledParams {
    pub enabled: bool,
}

// ---- HTML Widgets ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveHtmlWidgetParams {
    pub manifest: WidgetManifest,
    pub html: String,
    pub css: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateHtmlWidgetParams {
    pub id: String,
    pub name: String,
    #[serde(default, alias = "exampleId")]
    pub example_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewHtmlParams {
    #[serde(default, alias = "widgetId")]
    pub widget_id: Option<String>,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub css: Option<String>,
    #[serde(default)]
    pub manifest: Option<WidgetManifest>,
    #[serde(default)]
    pub params: Option<Map<String, Value>>,
    pub width: u32,
    pub height: u32,
    pub round: bool,
    #[serde(default, alias = "timeMs")]
    pub time_ms: Option<u64>,
}

fn unknown_method(method: &str) -> ApiError {
    ApiError::with_key(
        ErrorCode::NotFound,
        "errors.rpc.unknownMethod",
        format!("unknown RPC method: {method}"),
    )
    .with_param("method", method)
}

fn parse_params<T: DeserializeOwned>(method: &str, params: Value) -> Result<T, ApiError> {
    let normalized = if params.is_null() {
        Value::Object(Map::new())
    } else {
        params
    };
    serde_json::from_value(normalized).map_err(|e| {
        let detail = e.to_string();
        ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.rpc.invalidParams",
            detail.clone(),
        )
        .with_param("method", method)
        .with_param("detail", detail)
    })
}

fn to_json<T: Serialize>(val: T) -> Result<Value, ApiError> {
    serde_json::to_value(val).map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
}

macro_rules! dispatch_arm {
    (sync, $svc:ident, $origin:ident, $body:expr) => {{
        let res: crate::error::Result<_> = $body;
        to_json(res?)
    }};
    (blocking, $svc:ident, $origin:ident, $body:expr) => {{
        let svc_ref = Arc::clone($svc);
        let out = tokio::task::spawn_blocking(move || -> crate::error::Result<_> {
            let $svc = &svc_ref;
            $body
        })
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("rpc task failed: {e}")))??;
        to_json(out)
    }};
    (async_call, $svc:ident, $origin:ident, $body:expr) => {{
        let res: crate::error::Result<_> = ($body).await;
        to_json(res?)
    }};
}

macro_rules! define_rpc {
    ($(
        $method:ident ($params:ty, $kind:ident) => |$svc:ident, $p:ident, $origin:ident| $body:expr
    ),* $(,)?) => {
        /// All registered RPC method names in [`dispatch`].
        pub const METHODS: &[&str] = &[$(stringify!($method)),*];

        /// Dispatch a transport-independent JSON-RPC call onto [`AppService`].
        pub async fn dispatch(
            svc: &Arc<AppService>,
            method: &str,
            params: Value,
            origin: Origin,
        ) -> Result<Value, ApiError> {
            match method {
                $(
                    stringify!($method) => {
                        let $p: $params = parse_params(method, params)?;
                        let $origin = origin;
                        let $svc = svc;
                        dispatch_arm!($kind, $svc, $origin, $body)
                    }
                )*
                _ => Err(unknown_method(method)),
            }
        }
    };
}

define_rpc! {
    // ---- Runtime ----
    query(QueryParams, sync) => |svc, p, _origin| svc.query(p.q),
    execute(ExecuteParams, sync) => |svc, p, origin| svc.execute(p.cmd, origin),
    startup_error(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.startup_error()),
    daemon_status(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.daemon_status()),
    display_preview(DisplayPreviewParams, blocking) => |svc, p, _origin| svc.display_preview(DisplayPreviewRequest {
        device: p.device,
        display: p.display,
        path: p.path,
        fit: p.fit,
        rotation: p.rotation,
        mode: p.mode,
        max_edge: p.max_edge,
    }),
    read_zone_colors(ReadZoneColorsParams, blocking) => |svc, p, _origin| svc.read_zone_colors(&p.device, &p.zone),

    // ---- Canvases & Designs ----
    list_canvases(EmptyParams, blocking) => |svc, _p, _origin| svc.list_canvases(),
    import_canvas_asset(ImportCanvasAssetParams, blocking) => |svc, p, _origin| svc.import_canvas_asset(&p.source),
    save_canvas(SaveCanvasParams, blocking) => |svc, p, _origin| svc.save_canvas(p.design),
    rename_canvas(RenameCanvasParams, blocking) => |svc, p, _origin| svc.rename_canvas(&p.id, &p.name),
    duplicate_canvas(DuplicateCanvasParams, blocking) => |svc, p, _origin| {
        svc.duplicate_canvas(&p.id, &p.new_id, p.new_name, p.updated_at)
    },
    delete_canvas(IdParams, blocking) => |svc, p, _origin| svc.delete_canvas(&p.id),
    export_canvas_zip(ExportZipByIdParams, blocking) => |svc, p, _origin| {
        svc.export_canvas_zip(&p.id, Path::new(&p.zip_path))
    },
    export_canvas_data_zip(ExportCanvasDataZipParams, blocking) => |svc, p, _origin| {
        svc.export_canvas_data_zip(p.design, Path::new(&p.zip_path))
    },
    export_design_template_zip(ExportZipByIdParams, blocking) => |svc, p, _origin| {
        svc.export_design_template_zip(&p.id, Path::new(&p.zip_path))
    },
    import_design_zip(ZipPathParams, blocking) => |svc, p, _origin| {
        svc.import_design_zip(Path::new(&p.zip_path))
    },
    import_package_zip(ZipPathParams, blocking) => |svc, p, _origin| {
        svc.import_package_zip(Path::new(&p.zip_path))
    },
    list_design_templates(EmptyParams, blocking) => |svc, _p, _origin| Ok(svc.list_design_templates()),
    list_local_designs(EmptyParams, blocking) => |svc, _p, _origin| svc.list_local_designs(),
    apply_canvas_to_screen(ApplyCanvasToScreenParams, sync) => |svc, p, _origin| {
        svc.apply_canvas_to_screen(p.device, p.display, p.id)
    },
    preview_widget_sample(PreviewWidgetSampleParams, blocking) => |svc, p, _origin| {
        svc.preview_widget_sample(p.layer, p.width, p.height)
    },
    preview_design_thumbnail(PreviewDesignThumbnailParams, blocking) => |svc, p, _origin| {
        svc.preview_design_thumbnail(PreviewThumbnailRequest {
            width: p.width,
            height: p.height,
            round: p.round,
            background_color: p.background_color,
            background: p.background,
            layers: p.layers,
            max_edge: p.max_edge,
        })
    },

    // ---- Profiles & Config ----
    profile_list(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.profile_list()),
    profile_active(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.profile_active()),
    profile_save(ProfileSaveParams, sync) => |svc, p, _origin| svc.profile_save(p.name, p.id),
    profile_apply(IdParams, sync) => |svc, p, _origin| svc.profile_apply(&p.id),
    profile_rename(ProfileRenameParams, sync) => |svc, p, _origin| svc.profile_rename(&p.id, p.name),
    profile_delete(IdParams, sync) => |svc, p, _origin| svc.profile_delete(&p.id),
    profile_import(PathParams, blocking) => |svc, p, _origin| svc.profile_import(Path::new(&p.path)),
    profile_export(ProfileExportParams, blocking) => |svc, p, _origin| {
        svc.profile_export(&p.id, Path::new(&p.path))
    },
    config_import(PathParams, blocking) => |svc, p, _origin| svc.config_import(Path::new(&p.path)),
    config_export(PathParams, blocking) => |svc, p, _origin| svc.config_export(Path::new(&p.path)),

    // ---- i18n ----
    i18n_catalog(EmptyParams, blocking) => |svc, _p, _origin| Ok(svc.i18n_catalog()),
    i18n_get_locale(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_locale()),
    i18n_set_locale(LocaleTagParams, sync) => |svc, p, _origin| svc.set_locale(&p.tag),
    i18n_apply_tray(LocaleTagParams, sync) => |svc, p, _origin| svc.apply_tray_locale(&p.tag),

    // ---- MQTT ----
    get_mqtt_config(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_mqtt_config()),
    set_mqtt_config(MqttConfigParams, sync) => |svc, p, _origin| svc.set_mqtt_config(p.config),
    get_mqtt_status(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_mqtt_status()),
    get_mqtt_broker_status(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_mqtt_broker_status()),
    test_mqtt_connection(MqttConfigParams, async_call) => |svc, p, _origin| {
        svc.test_mqtt_connection(p.config)
    },
    get_discovered_mqtt_lights(EmptyParams, sync) => |svc, _p, _origin| {
        Ok(svc.get_discovered_mqtt_lights())
    },
    scan_mqtt_mdns(EmptyParams, sync) => |svc, _p, _origin| {
        svc.scan_mqtt_mdns();
        Ok(())
    },
    scan_mqtt(MqttConfigParams, sync) => |svc, p, _origin| svc.scan_mqtt(p.config),
    get_mqtt_subscriptions(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_mqtt_subscriptions()),

    // ---- HTTP API ----
    get_http_api(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_http_api()),
    set_http_api_config(HttpConfigParams, sync) => |svc, p, origin| {
        svc.set_http_api_config(p.config, origin)
    },
    regenerate_http_token(EmptyParams, sync) => |svc, _p, _origin| svc.regenerate_http_token(),
    get_http_api_status(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_http_api_status()),

    // ---- OpenRGB ----
    get_openrgb_server(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_openrgb_server()),
    set_openrgb_server_config(OpenRgbConfigParams, sync) => |svc, p, _origin| {
        svc.set_openrgb_server_config(p.config)
    },

    // ---- Store ----
    store_index(StoreIndexParams, blocking) => |svc, p, _origin| svc.store_index(p.refresh),
    store_updates(EmptyParams, blocking) => |svc, _p, _origin| svc.store_updates(),
    store_recommendations(EmptyParams, blocking) => |svc, _p, _origin| svc.store_recommendations(),
    store_install(IdParams, blocking) => |svc, p, _origin| svc.store_install(&p.id),
    store_uninstall(IdParams, blocking) => |svc, p, _origin| svc.store_uninstall(&p.id),
    store_installed(EmptyParams, blocking) => |svc, _p, _origin| svc.store_installed(),
    store_install_widget(IdParams, blocking) => |svc, p, _origin| svc.store_install_widget(&p.id),
    store_uninstall_widget(IdParams, blocking) => |svc, p, _origin| svc.store_uninstall_widget(&p.id),
    store_install_design(IdParams, blocking) => |svc, p, _origin| svc.store_install_design(&p.id),
    store_uninstall_design(IdParams, blocking) => |svc, p, _origin| svc.store_uninstall_design(&p.id),
    store_get_settings(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.store_get_settings()),
    store_set_settings(StoreSettingsParams, sync) => |svc, p, _origin| svc.store_set_settings(&p.settings),
    store_summary(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.store_summary()),

    // ---- App Settings, Paths, Logs, Platform, Auto-Profile, Update Skip ----
    get_onboarding(GetOnboardingParams, sync) => |svc, p, _origin| Ok(svc.get_onboarding(p.minimized)),
    set_onboarding(SetOnboardingParams, sync) => |svc, p, _origin| svc.set_onboarding(p.onboarding),
    get_app_settings(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_app_settings()),
    update_app_settings(UpdateAppSettingsParams, sync) => |svc, p, _origin| {
        svc.update_app_settings(p.settings)
    },
    get_auto_profile_config(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.get_auto_profile_config()),
    set_auto_profile_config(SetAutoProfileConfigParams, sync) => |svc, p, _origin| {
        svc.set_auto_profile_config(p.config)
    },
    list_running_processes(EmptyParams, blocking) => |svc, _p, _origin| Ok(svc.list_running_processes()),
    get_platform_capabilities(EmptyParams, sync) => |svc, _p, _origin| {
        Ok(svc.platform_capabilities())
    },
    get_foreground_helper(EmptyParams, async_call) => |svc, _p, _origin| async move {
        Ok(svc.get_foreground_helper().await)
    },
    install_foreground_helper(EmptyParams, async_call) => |svc, _p, _origin| {
        svc.install_foreground_helper()
    },
    config_dir_path(EmptyParams, sync) => |svc, _p, _origin| {
        Ok(svc.paths().config_dir.display().to_string())
    },
    log_dir(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.paths().log_dir.display().to_string()),
    get_paths(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.paths().clone()),
    app_update_skip(AppUpdateSkipParams, sync) => |svc, p, _origin| {
        svc.set_skipped_update_version(p.version)
    },
    app_update_skipped_version(EmptyParams, sync) => |svc, _p, _origin| {
        Ok(svc.skipped_update_version())
    },
    get_daemon_elevation(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.daemon_elevation_status()),
    set_daemon_run_as_admin(EnabledParams, sync) => |svc, p, _origin| svc.set_run_as_admin(p.enabled),

    // ---- HTML Widgets ----
    list_html_widgets(EmptyParams, blocking) => |svc, _p, _origin| Ok(svc.list_html_widgets()),
    get_html_widget(IdParams, blocking) => |svc, p, _origin| svc.get_html_widget(&p.id),
    save_html_widget(SaveHtmlWidgetParams, blocking) => |svc, p, _origin| {
        svc.save_html_widget(p.manifest, p.html, p.css)
    },
    create_html_widget(CreateHtmlWidgetParams, sync) => |svc, p, _origin| {
        svc.create_html_widget(p.id, p.name, p.example_id)
    },
    import_html_widget(ZipPathParams, blocking) => |svc, p, _origin| {
        svc.import_html_widget(Path::new(&p.zip_path))
    },
    export_html_widget(ExportZipByIdParams, blocking) => |svc, p, _origin| {
        svc.export_html_widget(&p.id, Path::new(&p.zip_path))
    },
    delete_html_widget(IdParams, sync) => |svc, p, _origin| svc.delete_html_widget(&p.id),
    preview_html(PreviewHtmlParams, blocking) => |svc, p, _origin| {
        svc.preview_html(HtmlPreviewRequest {
            widget_id: p.widget_id,
            html: p.html,
            css: p.css,
            manifest: p.manifest,
            params: p.params,
            width: p.width,
            height: p.height,
            round: p.round,
            time_ms: p.time_ms,
        })
    },
    html_context_sample(EmptyParams, sync) => |svc, _p, _origin| Ok(svc.html_context_sample()),
    html_engine_status(EmptyParams, blocking) => |svc, _p, _origin| Ok(svc.html_engine_status()),
    html_engine_download(EmptyParams, blocking) => |svc, _p, _origin| svc.html_engine_download(None),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};
    use zerorgb_api::{ControlPlane, Response};
    use zerorgb_core::device::{DeviceId, DeviceInfo, DeviceType, ZoneInfo, ZoneKind};
    use zerorgb_core::display::{CanvasLayerKind, DisplayInfo, DisplayShape, ImageFormat};
    use zerorgb_core::driver::{ClaimPlan, DeviceDriver, DriverFactory, OpenedEndpoint};
    use zerorgb_core::settings::DeviceSettings;
    use zerorgb_core::transport::{HidBackend, HidDevice, HidDeviceInfo, TransportInfo};
    use zerorgb_core::{AppPaths, LightingFrame, PlannedEndpoint, PRIMARY_ROLE};
    use zerorgb_html::{WidgetManifest, WidgetSize};
    use zerorgb_runtime::{Runtime, RuntimeConfig};

    use crate::capabilities::PlatformCapabilities;
    use crate::profiles::{AutoProfileRule, OnboardingStep, ProfileStore};
    use crate::secrets::MemorySecretStore;
    use crate::service::{ProfileService, ServiceOptions};
    use crate::watchers::{NoopDisplayPowerWatcher, NoopForegroundWatcher, NoopSessionLockWatcher};

    const DEV_ID: &str = "community.test/rpc1";

    struct FakeHid(HidDeviceInfo);
    impl HidDevice for FakeHid {
        fn info(&self) -> &HidDeviceInfo {
            &self.0
        }
        fn write(&mut self, data: &[u8]) -> zerorgb_core::Result<usize> {
            Ok(data.len())
        }
        fn send_feature_report(&mut self, _data: &[u8]) -> zerorgb_core::Result<()> {
            Ok(())
        }
        fn get_feature_report(&mut self, _buf: &mut [u8]) -> zerorgb_core::Result<usize> {
            Ok(0)
        }
        fn read_timeout(
            &mut self,
            _buf: &mut [u8],
            _timeout_ms: i32,
        ) -> zerorgb_core::Result<usize> {
            Ok(0)
        }
    }

    struct FakeBackend(Vec<HidDeviceInfo>);
    impl HidBackend for FakeBackend {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn enumerate(&self) -> zerorgb_core::Result<Vec<HidDeviceInfo>> {
            Ok(self.0.clone())
        }
        fn open(&self, info: &HidDeviceInfo) -> zerorgb_core::Result<Box<dyn HidDevice>> {
            Ok(Box::new(FakeHid(info.clone())))
        }
    }

    struct FakeDriver(DeviceInfo);
    impl DeviceDriver for FakeDriver {
        fn info(&self) -> &DeviceInfo {
            &self.0
        }
        fn render(&mut self, _frame: &LightingFrame) -> zerorgb_core::Result<()> {
            Ok(())
        }
    }

    struct FakeFactory;
    impl DriverFactory for FakeFactory {
        fn id(&self) -> &'static str {
            "community.test"
        }
        fn matches(&self, primary: &TransportInfo) -> bool {
            matches!(primary, TransportInfo::Hid(d) if d.vendor_id == 0x1234)
        }
        fn plan(&self, primary: &TransportInfo, _unclaimed: &[TransportInfo]) -> Option<ClaimPlan> {
            Some(ClaimPlan {
                endpoints: vec![PlannedEndpoint {
                    role: PRIMARY_ROLE.into(),
                    info: primary.clone(),
                    usb_interface: 0,
                    i2c_address: 0,
                    serial: Default::default(),
                }],
            })
        }
        fn device_id(&self, _plan: &ClaimPlan) -> DeviceId {
            DeviceId(DEV_ID.into())
        }
        fn create(
            &self,
            _endpoints: Vec<OpenedEndpoint>,
            _settings: &DeviceSettings,
        ) -> zerorgb_core::Result<Box<dyn DeviceDriver>> {
            Ok(Box::new(FakeDriver(DeviceInfo {
                id: DeviceId(DEV_ID.into()),
                plugin_id: "community.test".into(),
                name: "Test".into(),
                vendor: "Test".into(),
                device_type: Some(DeviceType::LedStrip),
                max_fps: 30,
                zones: vec![ZoneInfo {
                    id: "z0".into(),
                    name: "Z0".into(),
                    led_count: 10,
                    kind: ZoneKind::Linear,
                    hardware_effects: vec![],
                    animation_upload: None,
                    realtime_whole: false,
                    led_info: vec![],
                    group: None,
                    positions: None,
                }],
                fans: vec![],
                displays: vec![DisplayInfo {
                    id: "lcd".into(),
                    name: "LCD".into(),
                    width: 64,
                    height: 64,
                    shape: DisplayShape::default(),
                    format: ImageFormat::Rgb888,
                    max_fps: 20,
                    max_bytes: None,
                    has_brightness: true,
                    keepalive_ms: None,
                    rotation_offset: 0,
                    layers: None,
                }],
                sensors: vec![],
                settings: vec![],
            })))
        }
    }

    fn start_test_rt(paths: &AppPaths) -> Arc<Runtime> {
        let cfg = RuntimeConfig {
            plugin_dirs: vec![],
            state_path: paths.state_file(),
            enable_hidapi: false,
            enable_usb: false,
            enable_gpu_i2c: false,
            enable_smbus_ram: false,
            enable_serial: false,
            enable_virtual_demo: false,
            ..Default::default()
        };
        let dev = HidDeviceInfo {
            path: "hid://test".into(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page: 0,
            usage: 0,
            interface_number: 0,
            serial_number: Some("1".into()),
            manufacturer: None,
            product: None,
        };
        let rt = Runtime::start_with(
            cfg,
            vec![Arc::new(FakeBackend(vec![dev]))],
            vec![],
            vec![Arc::new(FakeFactory)],
            vec![],
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Response::Devices(devs)) = rt.query(Query::Devices) {
                if !devs.is_empty() {
                    return rt;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("test device did not appear");
    }

    fn assert_json_roundtrip<T: Serialize + DeserializeOwned>(val: &T) {
        let json_val = serde_json::to_value(val).unwrap();
        let decoded: T = serde_json::from_value(json_val.clone()).unwrap();
        let re_encoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(re_encoded, json_val);
    }

    #[test]
    fn every_daemon_method_is_registered_without_duplicates() {
        let expected = [
            // Runtime
            "query",
            "execute",
            "startup_error",
            "daemon_status",
            "display_preview",
            "read_zone_colors",
            // Canvases & Designs
            "list_canvases",
            "import_canvas_asset",
            "save_canvas",
            "rename_canvas",
            "duplicate_canvas",
            "delete_canvas",
            "export_canvas_zip",
            "export_canvas_data_zip",
            "export_design_template_zip",
            "import_design_zip",
            "import_package_zip",
            "list_design_templates",
            "list_local_designs",
            "apply_canvas_to_screen",
            "preview_widget_sample",
            "preview_design_thumbnail",
            // Profiles & Config
            "profile_list",
            "profile_active",
            "profile_save",
            "profile_apply",
            "profile_rename",
            "profile_delete",
            "profile_import",
            "profile_export",
            "config_import",
            "config_export",
            // i18n
            "i18n_catalog",
            "i18n_get_locale",
            "i18n_set_locale",
            "i18n_apply_tray",
            // MQTT
            "get_mqtt_config",
            "set_mqtt_config",
            "get_mqtt_status",
            "get_mqtt_broker_status",
            "test_mqtt_connection",
            "get_discovered_mqtt_lights",
            "scan_mqtt_mdns",
            "scan_mqtt",
            "get_mqtt_subscriptions",
            // HTTP API
            "get_http_api",
            "set_http_api_config",
            "regenerate_http_token",
            "get_http_api_status",
            // OpenRGB
            "get_openrgb_server",
            "set_openrgb_server_config",
            // Store
            "store_index",
            "store_updates",
            "store_recommendations",
            "store_install",
            "store_uninstall",
            "store_installed",
            "store_install_widget",
            "store_uninstall_widget",
            "store_install_design",
            "store_uninstall_design",
            "store_get_settings",
            "store_set_settings",
            "store_summary",
            // App Settings, Paths, Platform, Auto-Profile, Update Skip
            "get_onboarding",
            "set_onboarding",
            "get_app_settings",
            "update_app_settings",
            "get_auto_profile_config",
            "set_auto_profile_config",
            "list_running_processes",
            "get_platform_capabilities",
            "get_foreground_helper",
            "install_foreground_helper",
            "config_dir_path",
            "log_dir",
            "get_paths",
            "app_update_skip",
            "app_update_skipped_version",
            "get_daemon_elevation",
            "set_daemon_run_as_admin",
            // HTML Widgets
            "list_html_widgets",
            "get_html_widget",
            "save_html_widget",
            "create_html_widget",
            "import_html_widget",
            "export_html_widget",
            "delete_html_widget",
            "preview_html",
            "html_context_sample",
            "html_engine_status",
            "html_engine_download",
        ];

        let mut seen = HashSet::new();
        for &m in METHODS {
            assert!(seen.insert(m), "duplicate RPC method {m}");
        }
        assert_eq!(METHODS.len(), expected.len());
        for m in expected {
            assert!(seen.contains(m), "missing expected RPC method {m}");
        }
    }

    #[test]
    fn every_params_struct_round_trips_and_accepts_snake_case() {
        let sample_layer = CanvasLayer {
            id: "l1".into(),
            kind: CanvasLayerKind::Text {
                text: "hi".into(),
                font_size: 16.0,
                color: Rgb::WHITE,
                align: Default::default(),
            },
            x: 0.0,
            y: 0.0,
            w: 40.0,
            h: 20.0,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            locked: false,
        };
        let sample_design = SavedCanvasDesign {
            id: "c1".into(),
            name: "Canvas 1".into(),
            width: 128,
            height: 128,
            round: false,
            background_color: Rgb::BLACK,
            background: None,
            layers: vec![sample_layer.clone()],
            updated_at: 123,
        };
        let sample_manifest = WidgetManifest {
            id: "w1".into(),
            name: "Widget 1".into(),
            author: "Test".into(),
            version: "1.0.0".into(),
            fps: Some(10),
            license: "MIT".into(),
            default_size: WidgetSize { w: 100, h: 100 },
            min_size: None,
            aspect: None,
            tags: vec![],
            min_app_version: None,
            params: vec![],
        };

        assert_json_roundtrip(&EmptyParams {});
        assert_json_roundtrip(&QueryParams { q: Query::Devices });
        assert_json_roundtrip(&ExecuteParams {
            cmd: Command::Rescan,
        });
        assert_json_roundtrip(&DisplayPreviewParams {
            device: DEV_ID.into(),
            display: "lcd".into(),
            path: String::new(),
            fit: FitMode::Cover,
            rotation: 90,
            mode: Some(DisplayMode::Color {
                color: Rgb::new(255, 0, 0),
            }),
            max_edge: Some(256),
        });
        assert_json_roundtrip(&ReadZoneColorsParams {
            device: DEV_ID.into(),
            zone: "z0".into(),
        });
        assert_json_roundtrip(&ImportCanvasAssetParams {
            source: "C:/a.png".into(),
        });
        assert_json_roundtrip(&SaveCanvasParams {
            design: sample_design.clone(),
        });
        assert_json_roundtrip(&RenameCanvasParams {
            id: "c1".into(),
            name: "New".into(),
        });
        assert_json_roundtrip(&DuplicateCanvasParams {
            id: "c1".into(),
            new_id: "c2".into(),
            new_name: "Copy".into(),
            updated_at: 456,
        });
        assert_json_roundtrip(&IdParams { id: "c1".into() });
        assert_json_roundtrip(&ExportZipByIdParams {
            id: "c1".into(),
            zip_path: "/tmp/out.zip".into(),
        });
        assert_json_roundtrip(&ExportCanvasDataZipParams {
            design: sample_design,
            zip_path: "/tmp/data.zip".into(),
        });
        assert_json_roundtrip(&ZipPathParams {
            zip_path: "/tmp/in.zip".into(),
        });
        assert_json_roundtrip(&ApplyCanvasToScreenParams {
            device: DEV_ID.into(),
            display: "lcd".into(),
            id: "c1".into(),
        });
        assert_json_roundtrip(&PreviewWidgetSampleParams {
            layer: sample_layer.clone(),
            width: 100,
            height: 100,
        });
        assert_json_roundtrip(&PreviewDesignThumbnailParams {
            width: 120,
            height: 120,
            round: true,
            background_color: Rgb::BLACK,
            background: None,
            layers: vec![sample_layer],
            max_edge: Some(240),
        });
        assert_json_roundtrip(&ProfileSaveParams {
            name: "Night".into(),
            id: Some("p1".into()),
        });
        assert_json_roundtrip(&ProfileRenameParams {
            id: "p1".into(),
            name: "Day".into(),
        });
        assert_json_roundtrip(&PathParams {
            path: "/tmp/p.json".into(),
        });
        assert_json_roundtrip(&ProfileExportParams {
            id: "p1".into(),
            path: "/tmp/p.json".into(),
        });
        assert_json_roundtrip(&LocaleTagParams {
            tag: "zh-TW".into(),
        });
        assert_json_roundtrip(&MqttConfigParams {
            config: MqttConfig::default(),
        });
        assert_json_roundtrip(&HttpConfigParams {
            config: HttpConfig::default(),
        });
        assert_json_roundtrip(&OpenRgbConfigParams {
            config: OpenRgbConfig::default(),
        });
        assert_json_roundtrip(&StoreIndexParams { refresh: false });
        assert_json_roundtrip(&StoreSettingsParams {
            settings: StoreSettings::default(),
        });
        assert_json_roundtrip(&GetOnboardingParams { minimized: true });
        assert_json_roundtrip(&SetOnboardingParams {
            onboarding: Onboarding {
                completed: true,
                step: OnboardingStep::Finish,
            },
        });
        assert_json_roundtrip(&UpdateAppSettingsParams {
            settings: AppSettings {
                version: 1,
                saved_colors: vec!["#112233".into()],
                recent_colors: vec![],
            },
        });
        assert_json_roundtrip(&SetAutoProfileConfigParams {
            config: AutoProfileConfig {
                rules: vec![AutoProfileRule {
                    exe: "game.exe".into(),
                    profile_id: "p_default".into(),
                }],
                off_on_display_sleep: true,
                off_on_lock: true,
            },
        });
        assert_json_roundtrip(&AppUpdateSkipParams {
            version: Some("0.4.0".into()),
        });
        assert_json_roundtrip(&EnabledParams { enabled: true });
        assert_json_roundtrip(&SaveHtmlWidgetParams {
            manifest: sample_manifest.clone(),
            html: "<div></div>".into(),
            css: String::new(),
        });
        assert_json_roundtrip(&CreateHtmlWidgetParams {
            id: "w1".into(),
            name: "Widget 1".into(),
            example_id: Some("ring".into()),
        });
        assert_json_roundtrip(&PreviewHtmlParams {
            widget_id: None,
            html: Some("<div></div>".into()),
            css: Some(String::new()),
            manifest: Some(sample_manifest),
            params: Some(Map::new()),
            width: 200,
            height: 200,
            round: false,
            time_ms: Some(0),
        });

        // Also verify camelCase aliases work for callers migrating from Tauri invoke().
        let dup: DuplicateCanvasParams = serde_json::from_value(json!({
            "id": "a",
            "newId": "b",
            "newName": "Copy",
            "updatedAt": 1
        }))
        .unwrap();
        assert_eq!(dup.new_id, "b");
        assert_eq!(dup.new_name, "Copy");
        assert_eq!(dup.updated_at, 1);

        // Zero-arg methods accept null and {}.
        assert_eq!(
            parse_params::<EmptyParams>("profile_list", Value::Null).unwrap(),
            EmptyParams {}
        );
        assert_eq!(
            parse_params::<EmptyParams>("profile_list", json!({})).unwrap(),
            EmptyParams {}
        );
        assert_eq!(
            parse_params::<EmptyParams>("profile_list", json!(123))
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.rpc.invalidParams")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dispatch_executes_representative_methods_and_reports_errors() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let rt = start_test_rt(&paths);
        let profiles = Arc::new(ProfileStore::from_paths(
            &paths,
            Arc::new(MemorySecretStore::new()),
        ));
        let svc = ProfileService::start_with_options(
            paths.clone(),
            Some(Arc::clone(&rt)),
            None,
            profiles,
            Arc::new(NoopForegroundWatcher),
            Arc::new(NoopDisplayPowerWatcher),
            Arc::new(NoopSessionLockWatcher),
            PlatformCapabilities::default(),
            ServiceOptions {
                start_http: false,
                check_store_on_startup: false,
                ..Default::default()
            },
        );

        // Unknown method -> errors.rpc.unknownMethod
        let err = dispatch(&svc, "nonexistent_method", json!({}), Origin::Ui)
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert_eq!(err.key.as_deref(), Some("errors.rpc.unknownMethod"));

        // Invalid params -> errors.rpc.invalidParams with detail
        let err = dispatch(
            &svc,
            "profile_rename",
            json!({ "id": "p_default" }),
            Origin::Ui,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(err.key.as_deref(), Some("errors.rpc.invalidParams"));
        assert!(err
            .params
            .as_ref()
            .and_then(|p| p.get("detail"))
            .is_some_and(|d| !d.is_empty()));

        // Runtime query / execute / preview / read_zone_colors / startup_error
        let devs = dispatch(
            &svc,
            "query",
            json!({ "q": { "query": "devices" } }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(devs["kind"], "devices");
        assert_eq!(devs["data"].as_array().unwrap().len(), 1);

        dispatch(
            &svc,
            "execute",
            json!({
                "cmd": {
                    "cmd": "set_lighting",
                    "target": { "type": "zone", "device": DEV_ID, "zone": "z0" },
                    "mode": { "mode": "static", "color": "#112233" }
                }
            }),
            Origin::Ui,
        )
        .await
        .unwrap();

        assert_eq!(
            dispatch(&svc, "startup_error", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            Value::Null
        );
        assert_eq!(
            dispatch(
                &svc,
                "read_zone_colors",
                json!({ "device": DEV_ID, "zone": "z0" }),
                Origin::Ui
            )
            .await
            .unwrap(),
            Value::Null
        );
        let preview = dispatch(
            &svc,
            "display_preview",
            json!({
                "device": DEV_ID,
                "display": "lcd",
                "path": "",
                "fit": "cover",
                "rotation": 0,
                "mode": {
                    "mode": "canvas",
                    "background_color": "#ff0000",
                    "layers": []
                }
            }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert!(preview
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));

        // Profiles & config
        let saved = dispatch(
            &svc,
            "profile_save",
            json!({ "name": "Gaming" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        let pid = saved["id"].as_str().unwrap().to_owned();
        assert_eq!(
            dispatch(&svc, "profile_active", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            json!(pid)
        );
        dispatch(
            &svc,
            "profile_rename",
            json!({ "id": pid, "name": "Work" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        let list = dispatch(&svc, "profile_list", Value::Null, Origin::Ui)
            .await
            .unwrap();
        assert!(list.as_array().unwrap().iter().any(|p| p["name"] == "Work"));
        dispatch(
            &svc,
            "profile_apply",
            json!({ "id": "p_default" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        dispatch(&svc, "profile_delete", json!({ "id": pid }), Origin::Ui)
            .await
            .unwrap();

        // i18n + tray locale
        let cat = dispatch(&svc, "i18n_catalog", json!({}), Origin::Ui)
            .await
            .unwrap();
        assert!(cat["languages"].is_array());
        dispatch(&svc, "i18n_apply_tray", json!({ "tag": "ja" }), Origin::Ui)
            .await
            .unwrap();
        assert_eq!(svc.tray_locale().as_deref(), Some("ja"));
        dispatch(
            &svc,
            "i18n_set_locale",
            json!({ "tag": "zh-TW" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(
            dispatch(&svc, "i18n_get_locale", json!({}), Origin::Ui)
                .await
                .unwrap(),
            json!("zh-TW")
        );

        // HTTP API respects Origin::Api vs Origin::Ui
        let api_lockout = dispatch(
            &svc,
            "set_http_api_config",
            json!({ "config": { "enabled": false, "port": 6743, "allow_lan": false, "allowed_origins": [] } }),
            Origin::Api,
        )
        .await
        .unwrap_err();
        assert_eq!(
            api_lockout.key.as_deref(),
            Some("errors.http.cannotDisableOverHttp")
        );
        let ui_ok = dispatch(
            &svc,
            "set_http_api_config",
            json!({ "config": { "enabled": false, "port": 6743, "allow_lan": false, "allowed_origins": [] } }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(ui_ok["config"]["enabled"], false);
        assert!(dispatch(&svc, "get_http_api", Value::Null, Origin::Ui)
            .await
            .is_ok());

        // MQTT & OpenRGB
        assert!(dispatch(&svc, "get_mqtt_config", Value::Null, Origin::Ui)
            .await
            .is_ok());
        assert!(dispatch(&svc, "get_mqtt_status", Value::Null, Origin::Ui)
            .await
            .is_ok());
        let mqtt_err = dispatch(
            &svc,
            "test_mqtt_connection",
            json!({ "config": MqttConfig { host: String::new(), ..Default::default() } }),
            Origin::Ui,
        )
        .await
        .unwrap_err();
        assert_eq!(mqtt_err.code, ErrorCode::Internal);
        assert_eq!(
            mqtt_err.key.as_deref(),
            Some("errors.mqtt.connectionFailed")
        );
        assert!(
            dispatch(&svc, "get_openrgb_server", Value::Null, Origin::Ui)
                .await
                .is_ok()
        );

        // Store + cached summary + paths + update skip + settings + foreground helper
        let store_settings = dispatch(&svc, "store_get_settings", Value::Null, Origin::Ui)
            .await
            .unwrap();
        assert_eq!(store_settings["configured"], true);
        assert_eq!(
            dispatch(&svc, "store_summary", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            Value::Null
        );
        let got_paths = dispatch(&svc, "get_paths", Value::Null, Origin::Ui)
            .await
            .unwrap();
        assert_eq!(
            got_paths["config_dir"],
            paths.config_dir.to_string_lossy().as_ref()
        );
        assert_eq!(
            dispatch(&svc, "config_dir_path", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            json!(paths.config_dir.display().to_string())
        );
        assert_eq!(
            dispatch(&svc, "log_dir", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            json!(paths.log_dir.display().to_string())
        );
        dispatch(
            &svc,
            "app_update_skip",
            json!({ "version": "0.5.0" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(
            dispatch(&svc, "app_update_skipped_version", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            json!("0.5.0")
        );
        assert_eq!(
            dispatch(&svc, "get_foreground_helper", Value::Null, Origin::Ui)
                .await
                .unwrap(),
            json!("unneeded")
        );
        assert!(
            dispatch(&svc, "get_platform_capabilities", Value::Null, Origin::Ui)
                .await
                .is_ok()
        );
        let elev = dispatch(&svc, "get_daemon_elevation", Value::Null, Origin::Ui)
            .await
            .unwrap();
        assert_eq!(elev["run_as_admin"], false);
        let elev_err = dispatch(
            &svc,
            "set_daemon_run_as_admin",
            json!({ "enabled": true }),
            Origin::Ui,
        )
        .await
        .unwrap_err();
        assert_eq!(elev_err.code, ErrorCode::Unsupported);

        // Canvases & HTML widgets
        let created_widget = dispatch(
            &svc,
            "create_html_widget",
            json!({ "id": "rpc-w", "name": "RPC Widget", "example_id": "ring" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(created_widget["id"], "rpc-w");
        dispatch(
            &svc,
            "delete_html_widget",
            json!({ "id": "rpc-w" }),
            Origin::Ui,
        )
        .await
        .unwrap();

        let saved_canvas = dispatch(
            &svc,
            "save_canvas",
            json!({
                "design": {
                    "id": "rpc_c1",
                    "name": "RPC Canvas",
                    "width": 64,
                    "height": 64,
                    "round": false,
                    "background_color": "#000000",
                    "layers": [],
                    "updated_at": 1
                }
            }),
            Origin::Ui,
        )
        .await
        .unwrap();
        assert_eq!(saved_canvas["id"], "rpc_c1");
        dispatch(
            &svc,
            "apply_canvas_to_screen",
            json!({ "device": DEV_ID, "display": "lcd", "id": "rpc_c1" }),
            Origin::Ui,
        )
        .await
        .unwrap();
        dispatch(&svc, "delete_canvas", json!({ "id": "rpc_c1" }), Origin::Ui)
            .await
            .unwrap();

        svc.shutdown();
        rt.shutdown();
    }
}
