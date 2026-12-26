# zerorgb Headless Split — Phase 0 Design & Contracts

> Status: Phase 0 (design & contracts only; no behavior or code changes).
> Baseline: `origin/main` (`apps/zerorgb`, `crates/*`).

This document defines the contracts for splitting the Tauri desktop application (`apps/zerorgb`) so that a headless daemon (`zerorgb daemon` inside `apps/zerorgb-cli`, binary `zerorgb`) and the desktop shell share a single GUI-free service crate (`crates/zerorgb-service`, exposing `AppService`). `apps/zerorgb-cli` continues to run on the same machine as the active instance and talks exclusively over `zerorgb-pipe` (named pipe / Unix domain socket, peer-UID checked), while `crates/zerorgb-http` serves the Phase 3 web UI and external integrations.

---

## 1. Command Classification Table

All **101** Tauri commands registered in `apps/zerorgb/src-tauri/src/lib.rs:124-230` (across 14 modules under `apps/zerorgb/src-tauri/src/commands/`) are classified into three categories:

| Class | Count | Meaning |
|---|---:|---|
| `shared` | 64 | Identical logic in `AppService` for both `zerorgb` (Tauri) and `zerorgb daemon` (`apps/zerorgb-cli`). |
| `desktop-only` | 18 | GUI, tray, windowing, OS file manager, UAC/autostart/PawnIO, Tauri app updater, or desktop compositor helper; excluded from `zerorgb-service` and HTTP. |
| `differs-per-platform` | 19 | Exposed in both or differs in I/O/behavior between desktop and headless (e.g., local paths replaced by byte/asset APIs, platform capabilities, headless self-lockout/session rules, onboarding `minimized`). |
| **Total** | **101** | Verified against `#[tauri::command]` definitions and `tauri::generate_handler!`. |

> **Note on existing HTTP routes**: `crates/zerorgb-http/src/api.rs:68-174` already exposes `/v1/info`, `/v1/openapi.json`, `/v1/devices`, `/v1/devices/{id}`, `/v1/command`, `/v1/lighting`, `/v1/devices/{id}/lighting`, `/v1/devices/{id}/fans/{channel}`, `/v1/devices/{id}/displays/{display}`, `/v1/effects`, `/v1/sensors`, `/v1/profiles`, `/v1/profiles/{id}/apply`, and `/v1/events` (WS). Proposed routes below extend `/v1` additively.

### 1.1 `canvases` (16 commands — `apps/zerorgb/src-tauri/src/commands/canvases.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| canvases | `list_canvases` | `shared` | `list_canvases(&self)` | `GET /v1/canvases` | Reads `AppPaths::canvases_dir` (`canvases.rs:501`); returns `Vec<SavedCanvasSummary>` with inline PNG/JPEG data-URL thumbnails. |
| canvases | `import_canvas_asset` | `differs-per-platform` | `import_canvas_asset(&self, filename: &str, bytes: &[u8])` | `POST /v1/assets` | Currently takes local `source: String` (`canvases.rs:205`), enforces `<= 32 MiB` (`canvases.rs:172`), copies to `canvases/assets/picked/<hash12>/<name>`. Desktop reads local file then calls `AppService`; HTTP uploads raw/multipart bytes. |
| canvases | `save_canvas` | `shared` | `save_canvas(&self, design: SavedCanvasDesign)` | `PUT /v1/canvases/{id}` | Currently calls `persist_design_assets` (`canvases.rs:534`), copying local paths into `canvases/assets/<id>/`. Over HTTP, image refs are validated at import/save time: only server-managed asset refs are accepted. |
| canvases | `rename_canvas` | `shared` | `rename_canvas(&self, id: &str, name: &str)` | `PATCH /v1/canvases/{id}` | Updates `<id>.json` (`canvases.rs:553`). |
| canvases | `duplicate_canvas` | `shared` | `duplicate_canvas(&self, id: &str, new_id: &str, new_name: &str, updated_at: u64)` | `POST /v1/canvases/{id}/duplicate` | Clones JSON, thumbnail, and `canvases/assets/<id>/` (`canvases.rs:577`). |
| canvases | `delete_canvas` | `shared` | `delete_canvas(&self, id: &str)` | `DELETE /v1/canvases/{id}` | Deletes `<id>.json`, thumbnail, and `canvases/assets/<id>/` (`canvases.rs:628`). |
| canvases | `apply_canvas_to_screen` | `shared` | `apply_canvas_to_screen(&self, device: &str, display: &str, id: &str, origin: Origin)` | `POST /v1/devices/{id}/displays/{display}/canvas` | Reads saved canvas, resolves asset paths, queries `Query::Devices` for current brightness/rotation/hardware_layers, executes `Command::SetDisplay` (`canvases.rs:645`). |
| canvases | `preview_widget_sample` | `shared` | `preview_widget_sample(&self, layer: CanvasLayer, width: u32, height: u32)` | `POST /v1/canvases/preview-widget` | Returns PNG data-URL (`canvases.rs:687`). Any `CanvasLayerKind::Image { path, .. }` must resolve only inside managed assets over HTTP. |
| canvases | `preview_design_thumbnail` | `shared` | `preview_design_thumbnail(&self, req: PreviewThumbnailRequest)` | `POST /v1/canvases/preview-thumbnail` | Returns PNG data-URL (`canvases.rs:715`). `background` and image layer paths must resolve only inside managed assets over HTTP. |
| canvases | `export_canvas_zip` | `differs-per-platform` | `export_canvas_zip_bytes(&self, id: &str)` | `GET /v1/canvases/{id}/export` | Currently takes `zip_path: String` (`canvases.rs:768`). Desktop writes returned bytes to `zip_path`; HTTP streams `application/zip`. |
| canvases | `export_canvas_data_zip` | `differs-per-platform` | `export_canvas_data_zip_bytes(&self, design: SavedCanvasDesign)` | `POST /v1/canvases/export` | Currently takes `zip_path: String` (`canvases.rs:781`). Desktop writes bytes to `zip_path`; HTTP returns `application/zip`. |
| canvases | `export_design_template_zip` | `differs-per-platform` | `export_design_template_zip_bytes(&self, id: &str)` | `GET /v1/designs/{id}/export` | Currently takes `zip_path: String` (`canvases.rs:822`). Desktop writes bytes to `zip_path`; HTTP returns `application/zip`. |
| canvases | `list_design_templates` | `shared` | `list_design_templates(&self)` | `GET /v1/designs/templates` | Currently `resolve_design_paths` (`canvases.rs:919-952`) writes absolute server paths into `background` / `widgets[*].kind.path`. Updated to return relative/managed asset refs, never host paths. |
| canvases | `import_design_zip` | `differs-per-platform` | `import_design_zip_bytes(&self, zip_bytes: &[u8])` | `POST /v1/designs/import` | Currently takes `zip_path: String` (`canvases.rs:994`). Desktop reads file; HTTP uploads zip bytes (`<= 32 MiB`) and validates embedded refs at import time. |
| canvases | `import_package_zip` | `differs-per-platform` | `import_package_zip_bytes(&self, zip_bytes: &[u8])` | `POST /v1/packages/import` | Currently takes `zip_path: String` (`canvases.rs:1031`). Auto-detects design vs widget zip; HTTP uploads zip bytes (`<= 32 MiB`) and validates embedded refs at import time. |
| canvases | `list_local_designs` | `shared` | `list_local_designs(&self)` | `GET /v1/designs` | Lists installed + built-in designs with store `source` and thumbnail data-URL (`canvases.rs:1188`). |

### 1.2 `app_settings` (12 commands — `apps/zerorgb/src-tauri/src/commands/app_settings.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| app_settings | `get_app_settings` | `shared` | `get_app_settings(&self)` | `GET /v1/settings` | Reads `saved_colors` / `recent_colors` from `ProfileStore` (`app_settings.rs:32`). |
| app_settings | `update_app_settings` | `shared` | `update_app_settings(&self, settings: AppSettings)` | `PUT /v1/settings` | Validates & persists picker colors (`app_settings.rs:43`). |
| app_settings | `config_dir_path` | `shared` | `paths(&self) -> &AppPaths` | `GET /v1/system/paths` | Read-only display of active config dir (`app_settings.rs:55`). Remote web UI hides config/log dir rows when `!capabilities.open_local_folders`. |
| app_settings | `open_config_dir` | `desktop-only` | — | — | Launches local file manager (`explorer` / `xdg-open`) (`app_settings.rs:61`). |
| app_settings | `get_onboarding` | `differs-per-platform` | `get_onboarding(&self, minimized: bool)` | `GET /v1/onboarding` | Desktop passes `LaunchedMinimized.0` (`app_settings.rs:94`); headless passes `minimized: false`. |
| app_settings | `set_onboarding` | `shared` | `set_onboarding(&self, onboarding: Onboarding)` | `PUT /v1/onboarding` | Persists onboarding progress in `config.json` (`app_settings.rs:105`). |
| app_settings | `get_auto_profile_config` | `shared` | `get_auto_profile_config(&self)` | `GET /v1/auto-profile` | Reads `auto_profile_rules` and `off_on_display_sleep` (`app_settings.rs:117`). |
| app_settings | `set_auto_profile_config` | `shared` | `set_auto_profile_config(&self, config: AutoProfileConfig)` | `PUT /v1/auto-profile` | Persists rules, syncs `AutoProfileManager` (via `ForegroundWatcher` trait; no-op on headless) and display power listener (`app_settings.rs:126`). |
| app_settings | `list_running_processes` | `differs-per-platform` | `list_running_processes(&self)` | `GET /v1/auto-profile/processes` | Delegates to `ForegroundWatcher::list_processes()`. Desktop lists OS processes; headless returns `[]` (`capabilities.auto_profile == false`). |
| app_settings | `get_platform_capabilities` | `differs-per-platform` | `platform_capabilities(&self)` | `GET /v1/capabilities` | Desktop reports OS capabilities (`platform/mod.rs:15`); headless reports server capabilities (no elevation, pawnio, tray, dialogs, etc.). |
| app_settings | `get_foreground_helper` | `desktop-only` | — | — | Checks GNOME Shell Wayland extension (`app_settings.rs:157`). |
| app_settings | `install_foreground_helper` | `desktop-only` | — | — | Installs GNOME Shell Wayland extension (`app_settings.rs:162`). |

### 1.3 `store` (12 commands — `apps/zerorgb/src-tauri/src/commands/store.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| store | `store_index` | `shared` | `store_index(&self, refresh: bool)` | `GET /v1/store/index?refresh=` | Currently returns `CmdError` (`store.rs:123`); unified to `ApiError`. Reads/refreshes plugin store index. |
| store | `store_updates` | `shared` | `store_updates(&self)` | `GET /v1/store/updates` | Cached index updates (`store.rs:143`). |
| store | `store_recommendations` | `shared` | `store_recommendations(&self)` | `GET /v1/store/recommendations` | Matches `rt.present_endpoints()` against cached index (`store.rs:160`). |
| store | `store_install` | `shared` | `store_install(&self, id: &str)` | `POST /v1/store/plugins/{id}/install` | Downloads, verifies signature/sha256, extracts to `AppPaths::plugins_dir`, executes `Command::ReloadPlugins` and waits up to 5s (`store.rs:176`). |
| store | `store_uninstall` | `shared` | `store_uninstall(&self, id: &str)` | `DELETE /v1/store/plugins/{id}` | Removes store-installed plugin and reloads plugins (`store.rs:194`). |
| store | `store_installed` | `shared` | `store_installed(&self)` | `GET /v1/store/installed` | Lists loaded plugins with `Source` (`store.rs:214`). |
| store | `store_get_settings` | `shared` | `store_get_settings(&self)` | `GET /v1/store/settings` | Reads `store/settings.json` (`store.rs:224`). |
| store | `store_set_settings` | `shared` | `store_set_settings(&self, settings: StoreSettings)` | `PUT /v1/store/settings` | Writes `store/settings.json` (`store.rs:242`). |
| store | `store_install_widget` | `shared` | `store_install_widget(&self, id: &str)` | `POST /v1/store/widgets/{id}/install` | Installs verified widget to `AppPaths::widgets_dir` (`store.rs:249`). |
| store | `store_uninstall_widget` | `shared` | `store_uninstall_widget(&self, id: &str)` | `DELETE /v1/store/widgets/{id}` | Removes store widget (`store.rs:259`). |
| store | `store_install_design` | `shared` | `store_install_design(&self, id: &str)` | `POST /v1/store/designs/{id}/install` | Installs design + dependent widgets (`store.rs:266`). |
| store | `store_uninstall_design` | `shared` | `store_uninstall_design(&self, id: &str)` | `DELETE /v1/store/designs/{id}` | Removes store design (`store.rs:276`). |

### 1.4 `html_widgets` (11 commands — `apps/zerorgb/src-tauri/src/commands/html_widgets.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| html_widgets | `list_html_widgets` | `shared` | `list_html_widgets(&self)` | `GET /v1/widgets` | Lists installed + built-in widgets with sidecar thumbnail data-URL (`html_widgets.rs:189`). |
| html_widgets | `get_html_widget` | `shared` | `get_html_widget(&self, id: &str)` | `GET /v1/widgets/{id}` | Returns manifest + HTML/CSS source (`html_widgets.rs:277`). |
| html_widgets | `save_html_widget` | `shared` | `save_html_widget(&self, manifest, html, css)` | `PUT /v1/widgets/{id}` | Saves to `AppPaths::widgets_dir`, marks local in store, returns sidecar diagnostics (`html_widgets.rs:289`). |
| html_widgets | `create_html_widget` | `shared` | `create_html_widget(&self, id, name, example_id)` | `POST /v1/widgets` | Creates widget from example template (`html_widgets.rs:337`). |
| html_widgets | `import_html_widget` | `differs-per-platform` | `import_html_widget_bytes(&self, zip_bytes: &[u8])` | `POST /v1/widgets/import` | Currently takes `zip_path: String` (`html_widgets.rs:370`). Desktop reads file; HTTP uploads zip bytes (`<= 32 MiB`). |
| html_widgets | `export_html_widget` | `differs-per-platform` | `export_html_widget_bytes(&self, id: &str)` | `GET /v1/widgets/{id}/export` | Currently takes `zip_path: String` (`html_widgets.rs:387`). Desktop writes file; HTTP streams `application/zip`. |
| html_widgets | `delete_html_widget` | `shared` | `delete_html_widget(&self, id: &str)` | `DELETE /v1/widgets/{id}` | Deletes installed widget directory (`html_widgets.rs:399`). |
| html_widgets | `preview_html` | `shared` | `preview_html(&self, req: HtmlPreviewRequest)` | `POST /v1/widgets/preview` | Renders widget preview via `html_sidecar` + live/sample sensors (`html_widgets.rs:416`). |
| html_widgets | `html_context_sample` | `shared` | `html_context_sample(&self)` | `GET /v1/widgets/context-sample` | Returns live or sample `TemplateContext` (`html_widgets.rs:520`). |
| html_widgets | `html_engine_status` | `shared` | `html_engine_status(&self)` | `GET /v1/html-engine` | Queries `html_sidecar().status()` (`html_widgets.rs:530`). |
| html_widgets | `html_engine_download` | `shared` | `html_engine_download(&self)` | `POST /v1/html-engine/download` | Downloads, verifies minisig, installs sidecar to `AppPaths::bin_dir` (or sibling when portable), emits `zerorgb://html-engine` / `AppEvent::HtmlEngineProgress` (`html_widgets.rs:571`). |

### 1.5 `profiles` (10 commands — `apps/zerorgb/src-tauri/src/commands/profiles.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| profiles | `profile_list` | `shared` | `profile_list(&self)` | `GET /v1/profiles` | Already exposed in `zerorgb-http` (`api.rs:146`, returns `{ active, profiles }`). |
| profiles | `profile_active` | `shared` | `profile_active(&self)` | `GET /v1/profiles` | Covered by `GET /v1/profiles` (`active` field). |
| profiles | `profile_save` | `shared` | `profile_save(&self, name: String, id: Option<String>)` | `POST /v1/profiles` (new) / `PUT /v1/profiles/{id}` | Captures live device states via `capture::capture`, emits `AppEvent::ProfilesChanged` (`profiles.rs:25`). |
| profiles | `profile_apply` | `shared` | `profile_apply(&self, id: &str)` | `POST /v1/profiles/{id}/apply` | Already exposed in `zerorgb-http` (`api.rs:154`). Applies profile under `apply_depth` guard, emits `StateChanged` and `ProfilesChanged` (`profiles.rs:38`). |
| profiles | `profile_rename` | `shared` | `profile_rename(&self, id: &str, name: String)` | `PATCH /v1/profiles/{id}` | Renames profile and emits `ProfilesChanged` (`profiles.rs:61`). |
| profiles | `profile_delete` | `shared` | `profile_delete(&self, id: &str)` | `DELETE /v1/profiles/{id}` | Deletes profile, syncs `auto_profile` rules, emits `ProfilesChanged` (`profiles.rs:73`). |
| profiles | `profile_import` | `differs-per-platform` | `profile_import_bytes(&self, json_bytes: &[u8])` | `POST /v1/profiles/import` | Currently takes `path: String` (`profiles.rs:86`). Desktop reads file; HTTP uploads JSON bytes (`<= 1 MiB`), rejects non-managed asset paths at import time, emits `ProfilesChanged`. |
| profiles | `profile_export` | `differs-per-platform` | `profile_export_bytes(&self, id: &str)` | `GET /v1/profiles/{id}/export` | Currently takes `path: String` (`profiles.rs:97`). Desktop writes file; HTTP downloads JSON bytes. |
| profiles | `config_import` | `differs-per-platform` | `config_import_bytes(&self, json_bytes: &[u8])` | `POST /v1/config/import` | Currently takes `path: String` (`profiles.rs:106`). Merges profiles, locale, MQTT config (via `SecretStore`); HTTP uploads JSON bytes (`<= 4 MiB`), rejects non-managed asset paths at import time, emits `ProfilesChanged`. |
| profiles | `config_export` | `differs-per-platform` | `config_export_bytes(&self)` | `GET /v1/config/export` | Currently takes `path: String` (`profiles.rs:117`). Strips `http_token`, `saved_colors`, `recent_colors`; HTTP downloads JSON bytes. |

### 1.6 `mqtt` (9 commands — `apps/zerorgb/src-tauri/src/commands/mqtt.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| mqtt | `get_mqtt_config` | `shared` | `get_mqtt_config(&self)` | `GET /v1/mqtt/config` | Returns `MqttConfig` hydrated from `SecretStore` (`mqtt.rs:9`). Note: consider masking or omitting secrets in HTTP responses if desired, or keep parity behind auth. |
| mqtt | `set_mqtt_config` | `shared` | `set_mqtt_config(&self, config: MqttConfig)` | `PUT /v1/mqtt/config` | Normalizes/validates, stores passwords via `SecretStore`, updates `MqttManagerHandle` (`mqtt.rs:14`). |
| mqtt | `get_mqtt_status` | `shared` | `get_mqtt_status(&self)` | `GET /v1/mqtt/status` | Returns `MqttStatus` (`mqtt.rs:29`). |
| mqtt | `get_mqtt_broker_status` | `shared` | `get_mqtt_broker_status(&self)` | `GET /v1/mqtt/broker` | Returns built-in `BrokerStatus` (`mqtt.rs:92`). |
| mqtt | `test_mqtt_connection` | `shared` | `test_mqtt_connection(&self, config: MqttConfig)` | `POST /v1/mqtt/test` | Async connection test (`mqtt.rs:37`). Currently returns `Result<(), String>`; unify to `ApiError`. |
| mqtt | `get_discovered_mqtt_lights` | `shared` | `get_discovered_mqtt_lights(&self)` | `GET /v1/mqtt/discovered` | Returns `Vec<DiscoveredMqttLight>` (`mqtt.rs:42`). |
| mqtt | `scan_mqtt_mdns` | `shared` | `scan_mqtt_mdns(&self)` | `POST /v1/mqtt/scan-mdns` | Triggers mDNS scan (`mqtt.rs:51`). |
| mqtt | `scan_mqtt` | `shared` | `scan_mqtt(&self, config: MqttConfig)` | `POST /v1/mqtt/scan` | Validates, enables, persists, updates manager, rescans (`mqtt.rs:60`). |
| mqtt | `get_mqtt_subscriptions` | `shared` | `get_mqtt_subscriptions(&self)` | `GET /v1/mqtt/subscriptions` | Returns subscribed topic filters (`mqtt.rs:82`). |

### 1.7 `runtime` (6 commands — `apps/zerorgb/src-tauri/src/commands/runtime.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| runtime | `query` | `shared` | `query(&self, q: Query)` | `GET /v1/devices`, `/effects`, `/plugins`, `/status`, `/sensors`, `/sensor-status`, `/sources` | `zerorgb-http` currently exposes `/devices`, `/effects`, `/sensors`; Phase 2 adds `/v1/status`, `/v1/plugins`, `/v1/sources`, `/v1/sensor-status` (`runtime.rs:13`). |
| runtime | `execute` | `shared` | `execute(&self, cmd: Command, origin: Origin)` | `POST /v1/command` | Resolves managed asset paths on `SetDisplay`, executes on `ControlPlane`, and re-emits `StateChanged` even on no-op/failure (`runtime.rs:18-32`). Over HTTP, `validate::check_command` must reject arbitrary raw disk paths. |
| runtime | `startup_error` | `shared` | `startup_error(&self)` | `GET /v1/status` (or `/v1/startup-error`) | Returns runtime startup failure string if any (`runtime.rs:195`). |
| runtime | `display_preview` | `differs-per-platform` | `display_preview(&self, req: DisplayPreviewRequest)` | `POST /v1/displays/preview` | Currently takes raw `path: String` and optional `DisplayMode` (`runtime.rs:72`). Over HTTP, `path` and `mode` media fields must refer to managed asset IDs, never arbitrary local paths. |
| runtime | `read_zone_colors` | `shared` | `read_zone_colors(&self, device: &str, zone: &str)` | `GET /v1/devices/{id}/zones/{zone}/colors` | **Bypasses `ControlPlane`**: calls `runtime.read_direct(&id, &zone)` on a blocking thread (`runtime.rs:39-66`). |
| runtime | `read_media_preview` | `differs-per-platform` | `read_asset_bytes(&self, asset_ref: &str)` | `GET /v1/assets/{*id}` | **Raw bytes**: currently takes arbitrary `path: String`, returns `tauri::ipc::Response` (`Result<_, String>`) (`runtime.rs:154-191`). Over HTTP, must only serve server-managed assets, never arbitrary paths. |

### 1.8 `app_update` (5 commands — `apps/zerorgb/src-tauri/src/commands/app_update.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| app_update | `app_update_info` | `desktop-only` | — | — | Reads `tauri::AppHandle::package_info()`, `platform::is_portable()`, updater pubkey (`app_update.rs:110`). |
| app_update | `app_update_check` | `desktop-only` | — | — | Uses `tauri_plugin_updater` (`app_update.rs:154`). Currently returns `CmdError`. |
| app_update | `app_update_download` | `desktop-only` | — | — | Downloads installer via `tauri_plugin_updater`, emits `zerorgb://app-update` (`app_update.rs:161`). |
| app_update | `app_update_install` | `desktop-only` | — | — | Shuts down services and launches installer + `platform::restart` (`app_update.rs:197`). |
| app_update | `app_update_skip` | `desktop-only` | (`set_skipped_update_version` kept in `ProfileStore` config schema) | — | Stores skipped desktop app version in `config.json` (`app_update.rs:121`). |

### 1.9 `admin` (5 commands — `apps/zerorgb/src-tauri/src/commands/admin.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| admin | `get_admin_autostart_status` | `desktop-only` | — | — | Checks Windows UAC elevation, Task Scheduler, `tauri_plugin_autostart` (`admin.rs:85`). |
| admin | `set_run_as_admin` | `desktop-only` | — | — | Updates `run_as_admin` and migrates Task Scheduler / Registry autostart (`admin.rs:93`). |
| admin | `set_autostart` | `desktop-only` | — | — | Enables/disables Registry/DesktopEntry/TaskScheduler autostart (`admin.rs:126`). |
| admin | `relaunch_as_admin` | `desktop-only` | — | — | Windows UAC `ShellExecuteW("runas")` relaunch and desktop quit (`admin.rs:155`). |
| admin | `install_pawnio` | `desktop-only` | — | — | Windows PawnIO driver installer (`admin.rs:166`). |

### 1.10 `http_api` (4 commands — `apps/zerorgb/src-tauri/src/commands/http_api.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| http_api | `get_http_api` | `shared` | `get_http_config(&self)` / `get_http_token(&self)` | `GET /v1/http-api` | Reads `HttpConfig`, `HttpStatus`, and token (`http_api.rs:29`). `HttpServerHandle` status is supplied by host layer above `AppService`. |
| http_api | `set_http_api_config` | `differs-per-platform` | `set_http_api_config(&self, config: HttpConfig)` | `PUT /v1/http-api` | Saves config & ensures token (`http_api.rs:35`), notifies host `HttpServerHandle`. `zerorgb daemon` rejects `enabled: false` when the request comes over HTTP. |
| http_api | `regenerate_http_token` | `differs-per-platform` | `regenerate_http_token(&self)` | `POST /v1/http-api/regenerate-token` | Generates 32-byte token, saves via `SecretStore`, updates `HttpServerHandle` (`http_api.rs:57`). Over HTTP/headless, must also invalidate active web session cookies. |
| http_api | `get_http_api_status` | `shared` | `http_status(&self)` (via host adapter) | `GET /v1/http-api/status` | Returns `HttpStatus` (`http_api.rs:67`). |

### 1.11 `i18n` (4 commands — `apps/zerorgb/src-tauri/src/commands/i18n.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| i18n | `i18n_catalog` | `shared` | `i18n_catalog(&self)` | `GET /v1/i18n/catalog` | Scans `AppPaths::locales_dir` and plugin `locales/` dirs (`i18n.rs:11`). |
| i18n | `i18n_get_locale` | `shared` | `get_locale(&self)` | `GET /v1/i18n/locale` | Returns persisted locale tag (`i18n.rs:27`). |
| i18n | `i18n_set_locale` | `shared` | `set_locale(&self, tag: &str)` | `PUT /v1/i18n/locale` | Validates BCP-47-ish tag and persists (`i18n.rs:32`). Desktop wrapper also calls `system::set_tray_language`. |
| i18n | `i18n_apply_tray` | `desktop-only` | — | — | Relabels desktop tray menu without persisting (`i18n.rs:50`). |

### 1.12 `region` (3 commands — `apps/zerorgb/src-tauri/src/commands/region.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| region | `pick_region` | `desktop-only` | — | — | Spawns transparent Tauri overlay window (`region-picker`) over monitor (`region.rs:44`). |
| region | `region_pick_monitor` | `desktop-only` | — | — | Returns `PickerState::monitor` for overlay page (`region.rs:117`). |
| region | `finish_region_pick` | `desktop-only` | — | — | Completes `PickerState` oneshot and closes overlay window (`region.rs:127`). |

### 1.13 `openrgb` (2 commands — `apps/zerorgb/src-tauri/src/commands/openrgb.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| openrgb | `get_openrgb_server` | `shared` | `get_openrgb_info(&self)` | `GET /v1/openrgb` | Returns `OpenRgbConfig`, `OpenRgbStatus`, `Vec<ClientInfo>` (`openrgb.rs:32`). |
| openrgb | `set_openrgb_server_config` | `shared` | `set_openrgb_config(&self, config: OpenRgbConfig)` | `PUT /v1/openrgb` | Validates, persists, updates `OpenRgbServerHandle` (`openrgb.rs:37`). |

### 1.14 `logs` (2 commands — `apps/zerorgb/src-tauri/src/commands/logs.rs`)

| group | command | class | proposed AppService method | proposed HTTP route | notes |
|---|---|---|---|---|---|
| logs | `log_dir` | `shared` | `paths(&self) -> &AppPaths` | `GET /v1/system/paths` | Returns `AppPaths::log_dir` string (`logs.rs:16`). Hidden in remote web UI (`!capabilities.open_local_folders`). |
| logs | `open_log_dir` | `desktop-only` | — | — | Launches local file manager (`logs.rs:22`). |

---

## 2. `AppEvent`

### 2.1 Inventory of Current Tauri Events

Inspection of every `.emit(` call in `apps/zerorgb/src-tauri/src` shows **12** distinct `zerorgb://` Tauri event names (the original v2 plan counted 11 by grouping `zerorgb://app-update` and `zerorgb://app-update-available` as one `app-update` item):

| # | Tauri event name | Constant & emit site (`file:line`) | Payload Rust type (`file:line`) | Scope |
|---:|---|---|---|---|
| 1 | `zerorgb://event` | `EVENT_NAME` (`lib.rs:20`), emitted at `lib.rs:327`, `profiles/mod.rs:37` | `zerorgb_api::Event` (`crates/zerorgb-api/src/lib.rs:146-163`) | Shared (runtime) |
| 2 | `zerorgb://profiles` | `PROFILES_EVENT` (`commands/profiles.rs:8`), emitted at `commands/profiles.rs:11`, `lib.rs:320` | `ProfilesChanged` (`profiles/store.rs:19-22`) | Shared |
| 3 | `zerorgb://mqtt-status` | `MQTT_STATUS_EVENT` (`mqtt.rs:14`), emitted at `lib.rs:358` | `zerorgb_mqtt::MqttStatus` | Shared |
| 4 | `zerorgb://mqtt-broker` | `MQTT_BROKER_EVENT` (`mqtt.rs:15`), emitted at `lib.rs:377` | `zerorgb_mqtt::BrokerStatus` | Shared |
| 5 | `zerorgb://mqtt-discovered` | `MQTT_DISCOVERED_EVENT` (`mqtt.rs:16`), emitted at `lib.rs:361` | `Vec<zerorgb_mqtt::DiscoveredMqttLight>` | Shared |
| 6 | `zerorgb://http-status` | `HTTP_STATUS_EVENT` (`http_api.rs:13`), emitted at `lib.rs:393` | `zerorgb_http::HttpStatus` | Shared (via host hook) |
| 7 | `zerorgb://openrgb-status` | `OPENRGB_STATUS_EVENT` (`openrgb.rs:10`), emitted at `lib.rs:415` | `zerorgb_openrgb::OpenRgbStatus` | Shared |
| 8 | `zerorgb://openrgb-clients` | `OPENRGB_CLIENTS_EVENT` (`openrgb.rs:11`), emitted at `lib.rs:418` | `Vec<zerorgb_openrgb::ClientInfo>` | Shared |
| 9 | `zerorgb://store` | `STORE_EVENT` (`lib.rs:23`), emitted at `lib.rs:45` | `StoreStartupSummary { updates: usize, recommendations: usize }` (`lib.rs:46-50`) | Shared |
| 10 | `zerorgb://html-engine` | `HTML_ENGINE_EVENT` (`commands/html_widgets.rs:21`), emitted at `commands/html_widgets.rs:654` | `EngineProgress { downloaded: u64, total: Option<u64> }` (`commands/html_widgets.rs:536-539`) | Shared |
| 11 | `zerorgb://app-update` | `APP_UPDATE_EVENT` (`commands/app_update.rs:21`), emitted at `commands/app_update.rs:183` | `Progress { downloaded: u64, total: Option<u64> }` (`commands/app_update.rs:60-63`) | Desktop-only |
| 12 | `zerorgb://app-update-available` | `APP_UPDATE_AVAILABLE_EVENT` (`lib.rs:25`), emitted at `lib.rs:65` | `AvailableUpdate` (`commands/app_update.rs:48-57`) | Desktop-only |

### 2.2 Rust Enum Sketch (`crates/zerorgb-service`)

`AppService` owns a `tokio::sync::broadcast::Sender<AppEvent>` (capacity e.g. `256`). Because `app-update` uses `tauri-plugin-updater` (`desktop-only`), `zerorgb-service` defines the 10 shared service events, while the desktop Tauri shell emits the 2 `app-update*` events locally (or wraps `AppEvent` in a desktop-local bridge).

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSummaryPayload {
    pub updates: usize,
    pub recommendations: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Service-level broadcast events emitted by `AppService`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum AppEvent {
    /// Flattened/forwarded runtime event (`device_added`, `device_removed`, `state_changed`,
    /// `fan_telemetry`, `alert`).
    #[serde(untagged)]
    Runtime(zerorgb_api::Event),

    /// Emitted when profiles list or active profile changes (`zerorgb://profiles`).
    ProfilesChanged(ProfilesChanged),

    /// MQTT client connection state (`zerorgb://mqtt-status`).
    MqttStatus(zerorgb_mqtt::MqttStatus),
    /// Built-in MQTT broker status (`zerorgb://mqtt-broker`).
    MqttBroker(zerorgb_mqtt::BrokerStatus),
    /// Discovered MQTT lights (`zerorgb://mqtt-discovered`).
    MqttDiscovered(Vec<zerorgb_mqtt::DiscoveredMqttLight>),

    /// Local HTTP API server status (`zerorgb://http-status`).
    HttpStatus(zerorgb_http::HttpStatus),

    /// OpenRGB SDK server status (`zerorgb://openrgb-status`).
    OpenRgbStatus(zerorgb_openrgb::OpenRgbStatus),
    /// Connected OpenRGB SDK clients (`zerorgb://openrgb-clients`).
    OpenRgbClients(Vec<zerorgb_openrgb::ClientInfo>),

    /// Startup store check summary (`zerorgb://store`).
    StoreUpdates(StoreSummaryPayload),

    /// HTML renderer download progress (`zerorgb://html-engine`).
    HtmlEngineProgress(DownloadProgress),
}
```

> **Note on `#[serde(untagged)]`**: Because `zerorgb_api::Event` already uses `#[serde(tag = "event", content = "data", rename_all = "snake_case")]` (`crates/zerorgb-api/src/lib.rs:146`), serializing `AppEvent::Runtime(ev)` directly produces `{"event":"state_changed","data":{...}}` — identical to `zerorgb_api::Event`. For clarity and fast deserialization, a custom `Serialize` (or explicit `match`) can guarantee `AppEvent::Runtime(ev)` serializes with `ev`'s exact tag while the remaining 9 variants serialize as `{"event":"<snake_case>","data":...}` (`profiles_changed`, `mqtt_status`, `mqtt_broker`, `mqtt_discovered`, `http_status`, `openrgb_status`, `openrgb_clients`, `store_updates`, `html_engine_progress`).

### 2.3 Mapping to Tauri Emit & `/v1/events` WebSocket

1. **Desktop (`apps/zerorgb/src-tauri`)**:
   A single background task subscribes to `app_service.subscribe_events()` and translates each `AppEvent` to the exact existing Tauri event name and payload expected by `apps/zerorgb/src/lib/api.ts:59-63, 168, 203-204, 218-220` and `apps/zerorgb/src/lib/html-widgets.ts:77`:
   - `AppEvent::Runtime(ev)` → `app.emit("zerorgb://event", ev)`
   - `AppEvent::ProfilesChanged(p)` → `app.emit("zerorgb://profiles", p)`
   - `AppEvent::MqttStatus(st)` → `app.emit("zerorgb://mqtt-status", st)`
   - `AppEvent::MqttBroker(st)` → `app.emit("zerorgb://mqtt-broker", st)`
   - `AppEvent::MqttDiscovered(list)` → `app.emit("zerorgb://mqtt-discovered", list)`
   - `AppEvent::HttpStatus(st)` → `app.emit("zerorgb://http-status", st)`
   - `AppEvent::OpenRgbStatus(st)` → `app.emit("zerorgb://openrgb-status", st)`
   - `AppEvent::OpenRgbClients(list)` → `app.emit("zerorgb://openrgb-clients", list)`
   - `AppEvent::StoreUpdates(s)` → `app.emit("zerorgb://store", s)`
   - `AppEvent::HtmlEngineProgress(p)` → `app.emit("zerorgb://html-engine", p)`
   - Desktop-only `app-update` (`zerorgb://app-update`) and `app-update-available` (`zerorgb://app-update-available`) continue to be emitted directly by `commands/app_update.rs` and the desktop startup check.

2. **WebSocket `/v1/events` (`crates/zerorgb-http/src/ws.rs`)**:
   Current `/v1/events` (`ws.rs:22-149`, `docs/api.md:173-209`) sends:
   - On connect: `{"event":"devices","data":[...]}` (`ws.rs:51-53`).
   - Runtime events: `{"event":"device_added"|"device_removed"|"state_changed"|"fan_telemetry"|"alert","data":...}` (`ws.rs:118-120`).
   - On lag: `{"event":"resync","data":{"missed":n}}` followed by `devices` (`ws.rs:124-129`).
   - On incoming `{"type":"command",...}`: `{"event":"command_result","data":{"id":...,"ok":...}}` (`ws.rs:70-101`).

   Because WS frame changes are permitted without legacy compatibility shims:
   - `/v1/events` subscribes to `AppEvent` (injected via `AppService` / `EventStream`) and pushes all `AppEvent` variants directly in the same `{"event":"<snake_case>","data":...}` envelope (`device_added`, `device_removed`, `state_changed`, `fan_telemetry`, `alert`, plus `profiles_changed`, `mqtt_status`, `mqtt_broker`, `mqtt_discovered`, `http_status`, `openrgb_status`, `openrgb_clients`, `store_updates`, `html_engine_progress`).
   - Existing `?telemetry=0|1` filtering (`ws.rs:27-30`) for `fan_telemetry`, `devices` initial frame, `resync`, and incoming `command` / `command_result` frames remain intact.

---

## 3. `AppPaths`

### 3.1 Current Path Sites (`BaseDirs` & Hard-Coded Paths)

Every `directories::BaseDirs` or hard-coded path call site in the workspace:

| # | Current location (`file:line`) | Current resolution | Replaced by (`AppPaths` field) |
|---:|---|---|---|
| 1 | `apps/zerorgb/src-tauri/src/system/mod.rs:339-341` | `BaseDirs::config_dir().join("zerorgb")` (`config_dir()`) | `AppPaths::config_dir` (`config.json` at `paths.config_file()`) |
| 2 | `apps/zerorgb/src-tauri/src/system/mod.rs:344-346` | `config_dir()?.join("logs")` (`log_dir()`) | `AppPaths::log_dir` |
| 3 | `apps/zerorgb/src-tauri/src/commands/i18n.rs:22` | `system::config_dir().map(\|d\| d.join("locales"))` | `AppPaths::locales_dir` |
| 4 | `apps/zerorgb/src-tauri/src/commands/canvases.rs:40-44` | `system::config_dir()?.join("canvases")` (`canvases/assets`) | `AppPaths::canvases_dir` (assets under `paths.canvas_assets_dir()`) |
| 5 | `apps/zerorgb/src-tauri/src/commands/canvases.rs:46-50` | `system::config_dir()?.join("designs")` | `AppPaths::designs_dir` |
| 6 | `apps/zerorgb/src-tauri/src/commands/html_widgets.rs:54-62` | `system::config_dir()?.join("widgets")` | `AppPaths::widgets_dir` |
| 7 | `crates/zerorgb-runtime/src/lib.rs:120-141` | `BaseDirs::config_dir().join("zerorgb")` (`RuntimeConfig::from_env()`): `plugins/`, `state.json` | `AppPaths::plugins_dir`, `AppPaths::state_file` (passed via `RuntimeConfig`) |
| 8 | `crates/zerorgb-runtime/src/lib.rs:103-111` | `state_path.parent().join("cache").join("h264")` (`RuntimeConfig::h264_cache_dir()`) | `AppPaths::cache_dir.join("h264")` (explicit in `RuntimeConfig`) |
| 9 | `crates/zerorgb-runtime/src/display.rs:1421-1434` | `BaseDirs::config_dir().join("zerorgb").join("widgets")` (`default_widgets_dir()`, used by `load_widget_pkg`) | `AppPaths::widgets_dir` (passed into `DisplayEngine` & preview helpers; eliminate global `BaseDirs` lookup) |
| 10 | `crates/zerorgb-runtime/src/display.rs:1385-1394` | `ZERORGB_DUMP_FRAMES` or `BaseDirs::config_dir().join("zerorgb").join("dump-frames")` (`dump_dir()`) | `AppPaths::dump_frames_dir` (or `config_dir.join("dump-frames")`) passed via `RuntimeConfig` |
| 11 | `crates/zerorgb-runtime/src/html_sidecar.rs:98-100` | `BaseDirs::data_local_dir().join("zerorgb").join("bin")` (`local_engine_dir()`) | `AppPaths::bin_dir` (passed to `HtmlSidecar` config/init) |
| 12 | `crates/zerorgb-runtime/src/screen/linux/portal.rs:251-254` | `BaseDirs::config_dir().join("zerorgb").join("screencast.json")` (`Tokens::path()`) | `AppPaths::screencast_tokens_file` (desktop Linux only; passed via `RuntimeConfig` or `data_dir`) |
| 13 | `crates/zerorgb-store/src/store.rs:88-126` | `BaseDirs::config_dir().join("zerorgb")` (`StoreConfig::from_env()`): `store/`, `plugins/`, `widgets/`, `designs/` | `AppPaths::store_dir`, `plugins_dir`, `widgets_dir`, `designs_dir` |
| 14 | `apps/zerorgb/src-tauri/src/system/auto_profile/linux/gnome.rs:142-147` | `BaseDirs::data_dir().join("gnome-shell/extensions")` | **Desktop-only OS path** (must stay `$XDG_DATA_HOME/gnome-shell/extensions`, not `--config-dir`). |
| 15 | `apps/zerorgb/src-tauri/src/system/auto_profile/linux/toplevel.rs:191-199` | `BaseDirs::data_dir()` + `XDG_DATA_DIRS` | **Desktop-only OS path** (system `.desktop` lookup, not `--config-dir`). |
| 16 | `crates/zerorgb-pipe/src/lib.rs:42-59` | `$XDG_RUNTIME_DIR/<name>.sock` or `$HOME/.cache/zerorgb/<name>.sock` | Optional `AppPaths::pipe_dir` / `socket_path` override (Phase 2 adds `/run/zerorgb` group access). |

### 3.2 `AppPaths` Struct Sketch

```rust
use std::path::PathBuf;

/// Single source of truth for all zerorgb filesystem directories and files.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Bundled plugins next to executable (`<exe_dir>/plugins`, if present).
    pub exe_plugins_dir: Option<PathBuf>,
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
    pub fn default_system() -> Self {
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
    pub fn from_config_dir(root: PathBuf) -> Self {
        let bin_dir = root.join("bin");
        Self::from_root_with_bin(root, bin_dir)
    }

    fn from_root_with_bin(root: PathBuf, bin_dir: PathBuf) -> Self {
        let exe_plugins_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("plugins")));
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
            data_dir: root.clone(),
            config_dir: root,
            bin_dir,
            exe_plugins_dir,
        }
    }
}
```

### 3.3 Wiring `AppPaths` into Subsystems

1. **`RuntimeConfig`** (`crates/zerorgb-runtime/src/lib.rs:84-149`):
   - Add `widgets_dir: Option<PathBuf>`, `cache_dir: Option<PathBuf>`, `bin_dir: Option<PathBuf>`, `dump_frames_dir: Option<PathBuf>`, and `screencast_tokens_path: Option<PathBuf>`.
   - `RuntimeConfig::from_paths(&AppPaths)` populates `plugin_dirs` (`[exe_plugins_dir, paths.plugins_dir, ZERORGB_PLUGIN_DIRS...]`), `state_path: paths.state_file()`, `cache_dir: Some(paths.cache_dir)`, `widgets_dir: Some(paths.widgets_dir)`, `bin_dir: Some(paths.bin_dir)`, `screencast_tokens_path: Some(paths.screencast_tokens_file())`.
   - `RuntimeConfig::from_env()` remains as a convenience wrapper calling `AppPaths::default_system()` so existing tests/examples keep working.
2. **`StoreConfig`** (`crates/zerorgb-store/src/store.rs:70-137`):
   - Add `StoreConfig::from_paths(&AppPaths, app_version, supported_api)` setting `data_dir`, `plugins_dir`, `widgets_dir`, `designs_dir`, `store_dir`, `exe_plugins_dir` explicitly (rather than joining onto a single `data_dir` only, in case future systemd packaging splits `/etc/zerorgb` vs `/var/lib/zerorgb`).
3. **Display widgets (`crates/zerorgb-runtime/src/display.rs:1344-1434`)**:
   - `DisplayEngine::start(...)` and `Runner` receive `widgets_dir: PathBuf` from `RuntimeConfig`.
   - `html_overlays` and `load_widget_pkg` accept `widgets_dir: &Path` (with `load_widget_pkg_in(widgets_dir, id)`), and `default_widgets_dir()` is kept only as a deprecated fallback for callers that don't pass a path.
4. **HTML sidecar (`crates/zerorgb-runtime/src/html_sidecar.rs:98-159`)**:
   - `HtmlSidecar` stores an optional configured `bin_dir: Option<PathBuf>` initialized from `RuntimeConfig` (via `html_sidecar().configure_bin_dir(paths.bin_dir.clone())` or by making `HtmlSidecar` instantiable per `Runtime` with a `bin_dir`). Search order remains: `ZERORGB_HTML_RENDERER` → sibling of `current_exe()` → `bin_dir/zerorgb-html-renderer(.exe)`.

---

## 4. Traits

### 4.1 `SecretStore`

**Current behavior**:
- HTTP token: `apps/zerorgb/src-tauri/src/http_api.rs:10-42` (`keyring::Entry::new("zerorgb", "http_api_token")`); fallback in `profiles/store.rs:344-362` writes `http_token` into `config.json`.
- MQTT passwords: `apps/zerorgb/src-tauri/src/mqtt.rs:10-83` (`keyring::Entry::new("zerorgb", "mqtt_password")` and `"mqtt_builtin_password"`); fallback in `profiles/store.rs:312-333` writes `mqtt.password` / `mqtt.builtin.password` into `config.json`.
- `profiles/store.rs:47-74` (`write_atomic`) writes `config.json` with `std::fs::write` (default process umask, e.g. `0o644` on Linux — **not `0o600`**).

**Trait sketch**:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    HttpToken,
    MqttPassword,
    MqttBuiltinPassword,
}

impl SecretKey {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HttpToken => "http_api_token",
            Self::MqttPassword => "mqtt_password",
            Self::MqttBuiltinPassword => "mqtt_builtin_password",
        }
    }
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: SecretKey) -> Result<Option<String>, ApiError>;
    fn set(&self, key: SecretKey, value: Option<&str>) -> Result<(), ApiError>;
}
```

**Implementations**:
1. `KeyringWithFileFallback` (desktop & optional headless):
   - Reads/writes OS keyring (`keyring::Entry::new("zerorgb", key.as_str())`) first.
   - If the keyring backend is unavailable (`PlatformFailure`, `NoStorageAccess`, headless Linux without Secret Service D-Bus), transparently falls back to `FileSecretStore` at `AppPaths::secrets_file()`.
2. `FileSecretStore` (headless `zerorgb daemon` default):
   - Stores a JSON map `{ "<key>": "<secret>" }` in `AppPaths::secrets_file()`.
   - Writes atomically to a `.tmp` file opened with mode **`0o600`** (`std::os::unix::fs::OpenOptionsExt::mode(0o600)` + explicit `set_permissions(0o600)` on Unix; parent dir `0o700`), then renames over `secrets.json`. On Windows, creates the file under `%APPDATA%` / user profile (or sets restrictive DACL).
   - Never logs secret values.
3. `MemorySecretStore` (for unit tests).

**Secret handling policy (no migration code)**:
- **No migration from `config.json`**: `ProfileStore` and `AppService` read and write secrets exclusively via `SecretStore` (and never read or write `http_token`, `mqtt.password`, or `mqtt.builtin.password` in `config.json`). Users who previously fell back to storing tokens/passwords in `config.json` simply re-enter them after upgrading (to be documented in the release changeset).

### 4.2 `PlatformCapabilities`

**Current implementation**:
`apps/zerorgb/src-tauri/src/platform/mod.rs:15-24` defines `Capabilities` with 3 fields, returned by `get_platform_capabilities` (`apps/zerorgb/src-tauri/src/commands/app_settings.rs:151`) and stored in `useAppStore((s) => s.platform)` (`apps/zerorgb/src/store/runtime-sync.ts:36-37`, `apps/zerorgb/src/types/api.ts:523-530`).

**Extended struct** (extending the existing `get_platform_capabilities` payload rather than creating a parallel endpoint):

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlatformCapabilities {
    // Existing fields (names preserved):
    /// App can elevate / run as administrator (Windows desktop only).
    pub elevation: bool,
    /// Sensors/RAM lighting may require PawnIO driver installation (Windows desktop only).
    pub pawnio: bool,
    /// Auto-profile rules may need a desktop foreground helper (Linux Wayland desktop only).
    pub foreground_helper: bool,

    // Proposed additions (default false in headless):
    /// OS login autostart can be toggled from UI (desktop only).
    pub autostart: bool,
    /// Foreground-app auto-profile switching is available (desktop only).
    pub auto_profile: bool,
    /// In-app self-updater (`tauri-plugin-updater`) is available (desktop only).
    pub app_update: bool,
    /// Transparent monitor region-picker overlay is available (desktop Tauri only).
    pub region_picker: bool,
    /// Native OS file picker dialogs (`tauri-plugin-dialog`) are available (desktop Tauri only).
    pub local_file_dialogs: bool,
    /// Opening local folders in OS file manager is available (desktop Tauri only).
    pub open_local_folders: bool,
    /// System tray icon/menu exists (desktop Tauri only).
    pub tray: bool,
    /// Screen capture source (`DisplayOption` / `screen` effect param) is available.
    pub screen_capture: bool,
    /// Audio loopback capture source (`AudioDeviceOption`) is available.
    pub audio_capture: bool,
    /// "Lights off when display turns off" watcher is supported (at least one display connected).
    pub display_power_watch: bool,
}
```

- **Desktop Tauri**: sets `elevation`/`pawnio`/`foreground_helper` per OS as today, plus `autostart = true`, `auto_profile = true`, `app_update = true`, `region_picker = true`, `local_file_dialogs = true`, `open_local_folders = true`, `tray = true`; `screen_capture` and `audio_capture` reflect Cargo features and runtime availability; `display_power_watch = display_power_watcher.is_available()`.
- **Headless `zerorgb daemon`**: sets all desktop-only UI/OS flags to `false`; `screen_capture` and `audio_capture` become Cargo features in `zerorgb-runtime` and also probe runtime availability (display session / PulseAudio socket present); `display_power_watch` is `true` only when at least one display connector/console state is available (`false` when no display is connected, so the UI hides the option).
- **Web UI connected to desktop HTTP vs `zerorgb daemon`**: In Phase 3, the browser SPA intersects server capabilities with browser reality (`local_file_dialogs = false`, `region_picker = false`, `open_local_folders = false`, `app_update = false`, `tray = false`), while keeping `AppService` capability queries unified on `PlatformCapabilities` / `GET /v1/capabilities`.

### 4.3 `ForegroundWatcher`

**Current implementation**:
`apps/zerorgb/src-tauri/src/system/auto_profile/mod.rs` owns `AutoProfileManager` (`mod.rs:124-264`), which is tightly coupled to `tauri::AppHandle` (`sync_rules`, `ensure_worker`, `handle_foreground`). Platform backends live in:
- `apps/zerorgb/src-tauri/src/system/auto_profile/windows.rs` (`SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` + `CreateToolhelp32Snapshot`)
- `apps/zerorgb/src-tauri/src/system/auto_profile/linux.rs` + `linux/{x11,kwin,gnome,toplevel}.rs` + `/proc` scan.

**Trait sketch**:

```rust
use tokio::sync::mpsc;

pub trait ForegroundHook: Send {
    fn stop(self: Box<Self>);
}

pub trait ForegroundWatcher: Send + Sync {
    /// Start watching foreground window/process changes, sending `Option<String>` executable
    /// names on `tx`. Returning `None` disables hooking (e.g. headless mode).
    fn start(&self, tx: mpsc::UnboundedSender<Option<String>>) -> Option<Box<dyn ForegroundHook>>;

    /// List unique running process executable names for the rule-picker UI.
    fn list_processes(&self) -> Vec<String>;
}
```

- **Desktop (`apps/zerorgb`)**: `DesktopForegroundWatcher` delegates to `system::auto_profile::{windows,linux}::{start_hook, list_processes}`.
- **Headless (`zerorgb daemon` in `apps/zerorgb-cli`)**: `NoopForegroundWatcher` returns `None` from `start()` and `Vec::new()` from `list_processes()`. `AutoProfileManager` still lives in `zerorgb-service` (with zero Tauri dependency), keeps `auto_profile_rules` in `config.json` intact across headless edits, and never starts a background watcher thread.

### 4.4 `DisplayPowerWatcher`

**Current implementation**:
- Entry point: `apps/zerorgb/src-tauri/src/system/power/mod.rs:17-23` (`spawn_power_listener`, `set_display_off_enabled`).
- Lighting save/restore: `apps/zerorgb/src-tauri/src/system/power/lighting.rs:18-74` (`display_off`, `display_on`, `forget`).
- Windows: `apps/zerorgb/src-tauri/src/system/power/windows.rs:138-186` spawns a hidden top-level `WS_POPUP` window to receive `PBT_APMSUSPEND`, `PBT_APMRESUMEAUTOMATIC`, and `PBT_POWERSETTINGCHANGE` (`GUID_CONSOLE_DISPLAY_STATE`).
- Linux: `apps/zerorgb/src-tauri/src/system/power/linux/logind.rs:1-58` listens to `org.freedesktop.login1.Manager.PrepareForSleep`; `apps/zerorgb/src-tauri/src/system/power/linux/display.rs:1-110` polls X11 DPMS or `/sys/class/drm/card*-*/dpms` (`connectors_off`) every 1 s.

Sleep/resume (`logind` / `WM_POWERBROADCAST`) moves directly into `zerorgb-service`, while "lights off when display turns off" is injected via `DisplayPowerWatcher`:

```rust
use std::sync::Arc;

/// Watches console/monitor power state for the "lights off on display sleep" feature.
pub trait DisplayPowerWatcher: Send + Sync {
    /// True if at least one display output or console display state source is available.
    /// Feeds `PlatformCapabilities::display_power_watch`; when false, UI hides the option.
    fn is_available(&self) -> bool;

    /// Enable or disable watching. `on_change(true)` = display off, `on_change(false)` = display on.
    /// Disabling must stop any background watcher and reset transient saved-lighting state.
    fn set_enabled(&self, enabled: bool, on_change: Arc<dyn Fn(bool) + Send + Sync>);
}
```

- **Desktop (`apps/zerorgb`)**: keeps today's implementation (hidden top-level window `GUID_CONSOLE_DISPLAY_STATE` on Windows; X11 DPMS + `/sys/class/drm` polling on Linux).
- **Headless (`zerorgb daemon` in `apps/zerorgb-cli`)**:
  - **Linux**: polls `/sys/class/drm/card*-*/dpms` (`connectors_off` in `display.rs:94-110`) every 1–2 s — works from a `systemd` system service with no graphical session. Returns `is_available() == false` when `/sys/class/drm` has no `connected` connector.
  - **Windows**: receives `GUID_CONSOLE_DISPLAY_STATE` via the Windows service control handler (`SERVICE_CONTROL_POWEREVENT` / `RegisterPowerSettingNotification`). Returns `is_available() == false` when no display is attached.

---

## 5. Path-Based APIs → Bytes

**Deployment model split**:
- **Local CLI (`apps/zerorgb-cli`)**: runs on the same machine as `zerorgb` / `zerorgb daemon` (users SSH in) and talks **only** over `zerorgb-pipe` (named pipe / Unix domain socket, peer-UID checked). There is **no** remote CLI (`--server`, `zerorgb login`, `cli.toml`), **no** CLI asset upload, and **no** fallback to `localhost` HTTP. Local CLI keeps sending local paths over the pipe (`Origin::Cli`).
- **HTTP (`crates/zerorgb-http`)**: is for the Phase 3 web UI and external integrations. Exposing local filesystem paths over HTTP allows any authenticated client to probe file existence, read arbitrary images/JSON/zips from the server, or overwrite arbitrary server files. All HTTP path-based operations use bytes/stream payloads and server-managed asset IDs, with **no** fallback for legacy absolute media paths on HTTP.

### 5.1 Complete List of Commands Taking or Returning Local Paths

#### A. Commands taking explicit path parameters (14)

| Command (`file:line`) | Current path argument | Bytes / asset replacement | Proposed HTTP route & limit |
|---|---|---|---|
| `import_canvas_asset` (`commands/canvases.rs:205`) | `source: String` | Upload raw image bytes + filename; returns `{ id, path, mime, size }`. | `POST /v1/assets` (`<= 32 MiB`) |
| `export_canvas_zip` (`commands/canvases.rs:768`) | `zip_path: String` | Stream `application/zip` bytes in response body. | `GET /v1/canvases/{id}/export` |
| `export_canvas_data_zip` (`commands/canvases.rs:781`) | `zip_path: String` | Accept `SavedCanvasDesign` JSON, return `application/zip` bytes. | `POST /v1/canvases/export` (`<= 1 MiB` req) |
| `export_design_template_zip` (`commands/canvases.rs:822`) | `zip_path: String` | Stream `application/zip` bytes in response body. | `GET /v1/designs/{id}/export` |
| `import_design_zip` (`commands/canvases.rs:994`) | `zip_path: String` | Upload `.zip` bytes in request body; returns `ImportedDesign`. | `POST /v1/designs/import` (`<= 32 MiB`) |
| `import_package_zip` (`commands/canvases.rs:1031`) | `zip_path: String` | Upload `.zip` bytes in request body; returns `ImportedPackageSummary`. | `POST /v1/packages/import` (`<= 32 MiB`) |
| `profile_import` (`commands/profiles.rs:86`) | `path: String` | Upload profile JSON bytes in request body. | `POST /v1/profiles/import` (`<= 1 MiB`) |
| `profile_export` (`commands/profiles.rs:97`) | `path: String` | Return profile JSON bytes (`Content-Disposition: attachment`). | `GET /v1/profiles/{id}/export` |
| `config_import` (`commands/profiles.rs:106`) | `path: String` | Upload config JSON bytes in request body. | `POST /v1/config/import` (`<= 4 MiB`) |
| `config_export` (`commands/profiles.rs:117`) | `path: String` | Return sanitized config JSON bytes (`Content-Disposition: attachment`). | `GET /v1/config/export` |
| `import_html_widget` (`commands/html_widgets.rs:370`) | `zip_path: String` | Upload `.zip` bytes in request body; returns `WidgetManifest`. | `POST /v1/widgets/import` (`<= 32 MiB`) |
| `export_html_widget` (`commands/html_widgets.rs:387`) | `zip_path: String` | Stream `application/zip` bytes in response body. | `GET /v1/widgets/{id}/export` |
| `read_media_preview` (`commands/runtime.rs:154`) | `path: String` (returns `tauri::ipc::Response` bytes) | Fetch by server-managed asset ID/key instead of arbitrary path. | `GET /v1/assets/{*id}` |
| `display_preview` (`commands/runtime.rs:72`) | `path: String` (+ `mode` asset paths) | Accept managed asset ID/key (`asset_id` / `assets/...`) instead of arbitrary path. | `POST /v1/displays/preview` (`<= 1 MiB`) |

#### B. Commands accepting structs containing embedded media paths (4)

- `runtime::execute` (`commands/runtime.rs:18`): `Command::SetDisplay` carries `DisplayMode::Media { path }`, `Gauge { background }`, `Panel { background }`, and `Canvas { background, layers[*].kind.Image.path }`. Calls `resolve_mode_asset_paths` (`canvases.rs:105-122`).
- `canvases::save_canvas` (`commands/canvases.rs:528`): `SavedCanvasDesign.background` and `Image` layers call `persist_design_assets` (`canvases.rs:262-276`), which copies local files from `src` into `canvases/assets/<id>/`. Over HTTP, only managed asset refs may be passed (new images must first be uploaded via `POST /v1/assets`).
- `canvases::preview_widget_sample` (`commands/canvases.rs:687`): `CanvasLayerKind::Image { path }`.
- `canvases::preview_design_thumbnail` (`commands/canvases.rs:715`): `background: Option<String>` and `layers: Vec<CanvasLayer>`.

#### C. Commands returning filesystem paths in payloads (5)

- `app_settings::config_dir_path` (`commands/app_settings.rs:55`) and `logs::log_dir` (`commands/logs.rs:16`): return directory path strings.
- `html_widgets::html_engine_status` (`commands/html_widgets.rs:530`): `HtmlEngineStatus.path: Option<String>`.
- `runtime::query` (`commands/runtime.rs:13`): `PluginSummary.path` (`zerorgb-api/src/lib.rs:253`) and `StatusInfo.plugin_dirs` (`zerorgb-api/src/lib.rs:263`).
- `canvases::list_design_templates` (`commands/canvases.rs:957`): `resolve_design_paths` (`canvases.rs:919-952`) currently replaces relative `assets/...` in `design.json` with absolute server paths before returning JSON. Updated so templates return relative/managed asset refs (`designs/<id>/assets/...` or `assets/...`) instead of leaking host paths; remote web UI hides `config_dir_path` and `log_dir` when `!capabilities.open_local_folders`.

### 5.2 Server-Managed Asset Design

1. **Storage directory**:
   - Managed picked/uploaded assets live under `AppPaths::canvas_assets_dir()` (`<canvases_dir>/assets`):
     - Uploaded/picked media: `assets/picked/<sha256_12>/<sanitized_filename>` (matching existing `import_canvas_asset_into` at `canvases.rs:180-198`).
     - Per-canvas persisted copies: `assets/<canvas_id>/<filename>` (matching `save_canvas` at `canvases.rs:533`).
     - Installed design package assets: `<designs_dir>/<design_id>/assets/<filename>` (validated via `zerorgb_html::validate_relative_path`).
2. **Asset ID / reference format**:
   - Relative canonical key: `"assets/picked/<hash12>/<filename>"` (already used by `import_canvas_asset` and `resolve_canvas_asset_path_in` at `canvases.rs:76-99`) or `"assets/<canvas_id>/<filename>"`.
   - Over HTTP:
     - `POST /v1/assets` accepts either `multipart/form-data` (field `file`) or raw binary body (`Content-Type: image/png | image/jpeg | image/gif` + optional `X-Filename` header).
     - Server validates size (`<= 32 MiB`), extension/MIME, and magic bytes/header (`image::guess_format` for PNG/JPEG/GIF), computes SHA-256 `hash12`, writes atomically under `assets/picked/<hash12>/<sanitized_filename>`, and returns:
       ```json
       {
         "id": "picked/<hash12>/<filename>",
         "ref": "assets/picked/<hash12>/<filename>",
         "mime": "image/png",
         "size": 123456
       }
       ```
     - `GET /v1/assets/{*id}` (e.g. `GET /v1/assets/picked/<hash12>/<filename>` or `GET /v1/assets/<canvas_id>/<filename>`) validates relative path components (`Normal` only, no `..`, no absolute paths, canonicalized inside `canvas_assets_dir()`), and streams raw image bytes with `Content-Type` and `Cache-Control: private, max-age=31536000, immutable`.
     - `DELETE /v1/assets/{*id}` (added in Phase 2) deletes a managed asset under `canvas_assets_dir()` with the same containment checks; no automatic GC yet.
     - Notice `zerorgb-html` (`import_widget_zip` / `import_design_zip` / `export_widget_package` / `export_design_bundle_with_assets` at `crates/zerorgb-html/src/widget.rs:298-716`) currently takes `&Path` for `zip_path`. Phase 1/2 should add `*_reader` / `*_bytes` variants using `Cursor<&[u8]>` / `Cursor<Vec<u8>>` so `zerorgb-service` never needs temporary zip files on disk for HTTP uploads/downloads.

### 5.3 Per-Route Body Limits

- Current global limit: `MAX_BODY = 1024 * 1024` (1 MiB) in `crates/zerorgb-http/src/api.rs:28`, enforced by `json_body` (`api.rs:248`) and `ws.max_message_size(MAX_BODY)` (`ws.rs:39`).
- Proposed per-route limits (using Axum `DefaultBodyLimit` / explicit streaming cap):
  - Standard JSON control-plane / settings / profile routes (`/v1/command`, `/v1/lighting`, `/v1/profiles/import`, etc.): **`1 MiB`** (unchanged).
  - Config import (`POST /v1/config/import`): **`4 MiB`** (full `config.json` with multiple profiles).
  - Media upload (`POST /v1/assets`): **`32 MiB`** (`32 * 1024 * 1024`, matching `MAX_MEDIA_PREVIEW_BYTES` at `commands/runtime.rs:10`, `canvases.rs:172`, `validate.rs:8`).
  - Zip package upload (`POST /v1/designs/import`, `POST /v1/packages/import`, `POST /v1/widgets/import`): **`32 MiB`** (`32 * 1024 * 1024`, matching `MAX_ZIP_BYTES` at `crates/zerorgb-store/src/store.rs:18`).
  - Export / download routes (`GET /v1/assets/*`, `GET /v1/canvases/*/export`, etc.): streamed response, bounded on creation by the same 32 MiB asset/zip rules.

### 5.4 `validate.rs::check_media_path` & JSON Import Validation

Current `crates/zerorgb-http/src/validate.rs:16-86`:
1. `check_media_path` (`validate.rs:16-54`) currently **requires** `p.is_absolute()` (`validate.rs:27`) and runs `tokio::fs::metadata(p)` on arbitrary server filesystem paths (`validate.rs:37`).
2. **Gap in current code**: `check_command` (`validate.rs:58-85`) checks `Media.path`, `Gauge.background`, `Panel.background`, and `Canvas.layers[*].kind.Image.path`, **but omits `Canvas.background`** (`DisplayMode::Canvas { background: Some(p), .. }`)!

Required changes in `validate.rs` and HTTP import endpoints:
- **Reject** arbitrary absolute paths, drive letters, UNC paths, URLs, and `..` components on HTTP/WS commands (`Origin::Api`). There is **no** legacy fallback for raw filesystem paths over HTTP.
- **Require** a server-managed asset reference (e.g., `"assets/..."` validated via `resolve_canvas_asset_path_in` + `canonicalize().starts_with(&assets_root)`), and check that the managed asset exists, is a regular file, has an allowed extension (`png`, `jpg`, `jpeg`, `gif`), and is `<= 32 MiB`.
- Check **all** media fields including `DisplayMode::Canvas { background: Some(p), .. }`.
- **Validate paths inside JSON imported over HTTP at import time**:
  - `POST /v1/config/import`, `POST /v1/profiles/import`, `PUT /v1/canvases/{id}`, `POST /v1/designs/import`, `POST /v1/packages/import`, and `POST /v1/widgets/import` must recursively inspect every media path in the imported payload (`DisplayMode::{Media, Gauge, Panel, Canvas}` including `Canvas.background` and `CanvasLayerKind::Image.path`, `SavedCanvasDesign.background`, and `design.json` image refs) and reject (`400 invalid_argument`) anything that is not empty or a valid server-managed asset ref (or bundle-local `assets/...` inside an imported zip).
  - Because `profile_apply` (`profiles/apply.rs:39-49`) and `apply_canvas_to_screen` later execute inside the server and bypass HTTP `validate::check_command`, rejecting un-managed paths at import time is mandatory.
- Local `apps/zerorgb-cli` continues resolving `--image` / `--background` locally and sending paths over `zerorgb-pipe` (`Origin::Cli`, peer-UID checked).

---

## 6. Unified Error Shape

### 6.1 Current Error Types

1. **`ApiError`** (`crates/zerorgb-api/src/lib.rs:268-322`):
   ```rust
   pub struct ApiError {
       pub code: ErrorCode, // NotFound | InvalidArgument | Unsupported | PermissionDenied | Internal
       pub message: String,
       pub key: Option<String>,
       pub params: Option<BTreeMap<String, String>>,
   }
   ```
   Used by `ControlPlane` and 78+ Tauri commands (`apps/zerorgb/src-tauri/src/error.rs:1-16`).

2. **`CmdError`** (`apps/zerorgb/src-tauri/src/commands/store.rs:21-60`):
   ```rust
   pub struct CmdError {
       pub kind: String,
       pub message: String,
   }
   ```
   Used by the 12 `store` commands and 3 `app_update` commands (`app_update_check`, `app_update_download`, `app_update_install` at `app_update.rs:128-231`). `From<ApiError> for CmdError` (`store.rs:54-58`) discards `code`, `key`, and `params`, collapsing everything into `kind: "runtime"`.

3. **`HttpError` & WS `command_result`** (`crates/zerorgb-http/src/error.rs:8-65`, `crates/zerorgb-http/src/ws.rs:56, 70-101`):
   Serializes `{"error": {"code": "...", "message": "..."}}` (`error.rs:58-65`), currently dropping `ApiError::key` and `ApiError::params` in `From<ApiError> for HttpError` (`error.rs:48-55`) and in `ws.rs:93-99`.

4. **Ad-hoc `Result<_, String>`**:
   - `commands/runtime.rs:154`: `read_media_preview` returns `Result<tauri::ipc::Response, String>` with sentinel strings (`"missing"`, `"unsupported"`, `"too_large"`, `"not_file"`, `"io:..."`).
   - `commands/mqtt.rs:37`: `test_mqtt_connection` returns `Result<(), String>`.

### 6.2 How the Frontend Currently Consumes Errors

- `apps/zerorgb/src/lib/api.ts:65-86` (`formatApiError` / `errorMessage`):
  1. If `err.key` is a non-empty string, calls `i18n.t(err.key, { ...err.params, detail: err.params?.detail ?? err.message })`.
  2. Otherwise, if `err.code` is a non-empty string, translates `errors.code.${err.code}` with `{ detail: err.message }`.
  3. Otherwise returns `err.message`.
  - Note: `apps/zerorgb/src/lib/api-error.test.ts:34-66` scans all `.rs` files under `apps/zerorgb/src-tauri/src` and `crates/` for `"errors.<...>"` keys and asserts every key exists in `en.json`, `zh-TW.json`, and `zh-CN.json`.
- `apps/zerorgb/src/lib/api.ts:223-225` (`storeErrorKind`), `apps/zerorgb/src/components/plugins/store-utils.ts:30-35` (`storeErrorText`), and `apps/zerorgb/src/components/settings/app-update-section.tsx:61-64`:
  - Expect `{ kind, message }` (`StoreCmdError`) and translate `plugins.store.errors.${kind}` or `settings.appUpdate.errors.${kind}`.
- `apps/zerorgb/src/hooks/use-media-preview.ts:23-31` (`parseMediaError`):
  - Parses raw string sentinels from `read_media_preview` (`"missing"`, `"unsupported"`, `"too_large"`, `"not_file"`, `"io:..."`).

### 6.3 Proposed Single Error Shape

Unify on `zerorgb_api::ApiError` everywhere (service, Tauri commands, HTTP error body, WS `command_result`):

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<BTreeMap<String, String>>,
}
```

1. **HTTP / WS wire alignment**:
   - Update `HttpError` (`crates/zerorgb-http/src/error.rs`) and `ws::handle_frame` (`crates/zerorgb-http/src/ws.rs`) directly to serialize `ApiError` (`code`, `message`, optional `key`, optional `params`):
     ```json
     { "error": { "code": "not_found", "message": "no such profile: p1", "key": "errors.profile.notFound", "params": { "id": "p1" } } }
     ```
2. **Eliminate `CmdError`**:
   - Map `StoreError` (`crates/zerorgb-store/src/error.rs:4-56`) directly to `ApiError` with:
     - `code`: `NotFound -> ErrorCode::NotFound`, `Incompatible | Index | Package | Signature | Checksum -> ErrorCode::InvalidArgument`, `NotConfigured | Network | Io -> ErrorCode::Internal`.
     - `key`: `"errors.store.<kind>"` (e.g., `"errors.store.not_configured"`, `"errors.store.network"`, `"errors.store.signature"`, etc.) + `params: { "detail": e.to_string() }`.
   - Map `app_update` errors similarly to `ApiError` with `key = "errors.appUpdate.<kind>"`.
   - Map `test_mqtt_connection` to `ApiError::with_key(ErrorCode::Internal, "errors.mqtt.connectionFailed", detail)`.
   - Map `read_media_preview` / `GET /v1/assets/{*id}` errors to `ApiError` with `errors.media.{missing,unsupported,tooLarge,notFile,io}`.
   - Add the new `errors.store.*`, `errors.appUpdate.*`, `errors.mqtt.*`, `errors.media.*` keys to `en.json`, `zh-TW.json`, `zh-CN.json` and update `storeErrorText` / `AppUpdateSection` to use `formatApiError`, removing `CmdError` and `StoreCmdError` without a compatibility shim.

---

## 7. Phase 1 Coupling Notes & Migration Plan

### 7.1 Cycles & Coupling to Break First

1. **`AppState` ↔ `AutoProfileManager` ↔ `AppHandle` cycle**:
   - `AppState` (`state.rs:14`) holds `auto_profile: Arc<AutoProfileManager>`.
   - `AutoProfileManager::sync_rules(&self, app: &AppHandle, rules)` (`system/auto_profile/mod.rs:141`) spawns a worker task (`mod.rs:189`) holding `AppHandle`, and `handle_foreground` (`mod.rs:212`) calls `app.try_state::<AppState>()` to read `runtime`, `profiles`, call `begin_apply()`, and call `profiles::emit_device_states(app, rt, &touched)`.
   - **Break**: Move `AutoProfileManager` into `zerorgb-service` taking `Arc<dyn ForegroundWatcher>` and an `Arc<ProfileApplier>` (or `Weak<ServiceInner>` holding `runtime`, `profiles`, `apply_depth`, `events: broadcast::Sender<AppEvent>`). It never sees `AppHandle` and emits `AppEvent::Runtime(Event::StateChanged(snap))` directly onto the service broadcast channel.

2. **`profiles/apply.rs` → `commands/canvases.rs` → `commands/html_widgets.rs` cross-module dependencies**:
   - `profiles/apply.rs:42` calls `crate::commands::canvases::resolve_mode_asset_paths`.
   - `commands/runtime.rs:24, 103, 155` calls `canvases::resolve_mode_asset_paths` and `canvases::resolve_canvas_asset_path`.
   - `commands/canvases.rs:483, 757, 899` calls `html_widgets::sample_context` and `html_widgets::find_widget`.
   - **Break**: Extract an `assets` module (wrapping `AppPaths::canvases_dir` and `resolve_mode_asset_paths`) and an `html_widgets` core module at the bottom of `zerorgb-service` before extracting `canvases` and `profiles`.

3. **`lib.rs` runtime event loop, `apply_depth`, and 500 ms debounced config write**:
   - `lib.rs:277-340` spawns:
     - The **500 ms trailing debounced auto-save task** (`autosave_notify: Arc<tokio::sync::Notify>` calling `st.profiles.flush()`).
     - The **runtime event task** (`rt.subscribe()`) calling `profiles::apply::handle_runtime_event(rt, &st.profiles, &st.auto_profile, &st.apply_depth, &ev)` (`profiles/apply.rs:95-185`), emitting `DeviceAdded` snapshots (`emit_device_states`), triggering `autosave_notify.notify_one()`, and forwarding `PROFILES_EVENT` and `EVENT_NAME`.
   - `apply_depth: AtomicUsize` (`state.rs:18, 30-33`) prevents `StateChanged` events emitted during `apply_profile`, `AutoProfileManager`, or hot-plug `apply_device` from overwriting the active profile via `upsert_device_deferred`.
   - **Move together**: All of `handle_runtime_event`, `apply_depth` / `ApplyGuard`, the 500 ms debounced flush task, and final `profiles.flush()` on `AppService::shutdown()` move into `AppService::start(...)` so `zerorgb daemon` shares the exact same auto-save, migration seeding, and hot-plug profile behavior.

4. **Keeping `HttpServerHandle` above `AppService`**:
   - `zerorgb-http` takes `Arc<dyn ControlPlane>` and `Option<Arc<dyn ProfileProvider>>` (`crates/zerorgb-http/src/manager.rs:42-48`).
   - Placing `HttpServerHandle` above `AppService` (owned by `apps/zerorgb` and `zerorgb daemon` in `apps/zerorgb-cli`, not inside `zerorgb-service`) prevents a crate dependency cycle (`zerorgb-http` ↔ `zerorgb-service`).
   - `AppService` owns `http_config` + `http_token` in `ProfileStore` + `SecretStore`, and accepts an optional `HttpControl` trait (`update_config(&self, HttpConfig)`, `set_token(&self, String)`, `status(&self) -> HttpStatus`) injected after `HttpServerHandle::start` (or updated via a late-bound `OnceLock` / `Arc<Mutex<Option<...>>>`).

### 7.2 Proposed Order of Small Phase 1 PRs

1. **PR 1 — `zerorgb-service` skeleton + `AppPaths` + traits + `AppEvent` + unified `ApiError`**:
   - Create `crates/zerorgb-service` with `AppPaths`, `SecretStore` (`KeyringWithFileFallback`, `FileSecretStore` with `0o600`), `PlatformCapabilities`, `ForegroundWatcher`, `DisplayPowerWatcher`, and `AppEvent`.
   - Wire `AppPaths` into `RuntimeConfig`, `StoreConfig`, `display.rs` (`widgets_dir`, `dump_frames_dir`), `html_sidecar.rs` (`bin_dir`), and `screen/linux/portal.rs`.
   - Update `HttpError` and `ws.rs` to use the unified `ApiError` shape (`code`, `message`, `key`, `params`) and push `AppEvent` frames directly.
2. **PR 2 — Extract `assets`, `html_widgets`, and `canvases` into `zerorgb-service`**:
   - Break `canvases` ↔ `html_widgets` coupling; add byte-based zip import/export helpers in `zerorgb-html` (`import_*_bytes`, `export_*_bytes`).
   - Return relative/managed asset refs from `list_design_templates` instead of host paths, and enforce import-time asset-ref validation for HTTP JSON/zip imports.
   - Desktop commands become thin wrappers reading/writing local paths or calling `AppService`.
3. **PR 3 — Extract `profiles`, `AutoProfileManager`, `system::power`, and runtime event / debounced flush loop into `zerorgb-service`**:
   - Break `AppState` ↔ `AutoProfileManager` ↔ `AppHandle` cycle using `ForegroundWatcher` and `AppEvent`.
   - Move sleep/resume (`logind` / `WM_POWERBROADCAST`) and `DisplayPowerWatcher`-backed display-off lighting (`lighting.rs`) into `zerorgb-service`.
   - Move `handle_runtime_event`, `apply_depth`, `capture`, `apply`, and the 500 ms trailing debounced `flush()` into `AppService` (no secret migration from `config.json`).
4. **PR 4 — Extract `store`, `app_settings`, `i18n`, and `runtime` helpers (`execute`, `read_zone_colors`, `display_preview`) into `zerorgb-service`**:
   - Unify `CmdError` into `ApiError` (`errors.store.*` + i18n locale keys).
   - Desktop keeps `app_update`, `admin`, `region`, `open_*_dir`, `i18n_apply_tray`, and `foreground_helper` commands.
5. **PR 5 — Extract `mqtt`, `openrgb`, and `http_api` management into `zerorgb-service` & wire Tauri `AppEvent` bridge**:
   - `AppService` owns `MqttManagerHandle` and `OpenRgbServerHandle`, emits their events onto `AppEvent`, and coordinates `HttpControl` (with `zerorgb daemon` rejecting HTTP-initiated `enabled: false`).
   - Verify `cargo tree -p zerorgb-service` contains **zero** `tauri` dependencies and all existing Rust/frontend tests pass with unchanged desktop behavior.
6. **Phase 2 integration in `apps/zerorgb-cli` (`zerorgb daemon`)**:
   - Wire `Cmd::Daemon` under the `daemon` feature in `apps/zerorgb-cli`, refactor `fn main()` for lazy initialization and `CHILD_ARG` interception, split capture features in `zerorgb-runtime`, add Windows elevated pipe ACLs and `PermissionDenied` handling, and ship the `zerorgb-headless` Linux package alongside client-only Windows `zerorgb.exe` bundles (see Section 9).

---

## 8. Resolved Design Decisions

All Phase 0 design questions have been resolved:

1. **Single daemon+CLI binary & deployment scope**: The headless daemon is `zerorgb daemon` inside `apps/zerorgb-cli` (binary `zerorgb`, no separate daemon crate or binary). `apps/zerorgb-cli` runs on the same machine as `zerorgb` / `zerorgb daemon` (via SSH) and talks **only** over `zerorgb-pipe` (peer-UID checked), keeping local path arguments over the pipe with **no** `localhost` HTTP fallback, **no** `--server`, **no** `zerorgb login`, and **no** `cli.toml`. `crates/zerorgb-http` serves the Phase 3 web UI and external integrations.
2. **No backward-compatibility shims**: No fallback for legacy absolute media paths on HTTP; no migration of secrets from `config.json` (users re-enter HTTP token / MQTT password; documented in the changeset); `/v1/events` WS frame format and `HttpError` shape update directly without compat flags.
3. **JSON import validation over HTTP**: All paths inside JSON imported over HTTP (`config`, `profiles`, `canvases`, `designs`, `widgets`) are validated at import time to accept only server-managed asset refs, since `apply_profile` later executes server-side and skips HTTP `validate::check_command`.
4. **Assets & paths**: Phase 2 adds `DELETE /v1/assets/{*id}` (no automatic GC yet); `list_design_templates` returns relative/asset refs rather than host paths; the remote web UI hides `config_dir` / `log_dir` paths; `zerorgb daemon` rejects disabling HTTP (`enabled: false`) when requested over HTTP.
5. **Power & display-off**: Sleep/resume (`logind` / `WM_POWERBROADCAST`) moves into `zerorgb-service`. Display-off lighting moves into `zerorgb-service` behind `DisplayPowerWatcher` (desktop keeps current impl; `zerorgb daemon` polls `/sys/class/drm/card*-*/dpms` every 1–2 s on Linux and uses `GUID_CONSOLE_DISPLAY_STATE` via the Windows service control handler on Windows; when no display is connected, `PlatformCapabilities` reports it unsupported and UI hides the option).
6. **Screen & audio capture features**: `ashpd`, `gstreamer*`, `pulseaudio`, and `x11rb` capture support in `zerorgb-runtime` (and Windows DXGI / Media Foundation capture) become Cargo features, and `PlatformCapabilities` also probes runtime availability (display / PulseAudio present).

---

## 9. Single Binary: `zerorgb daemon`

The headless daemon is a `daemon` subcommand of `apps/zerorgb-cli` (binary `zerorgb`, rather than a separate daemon crate or binary). Because the CLI is same-machine only (`zerorgb-pipe`, `WIRE_VERSION` at `crates/zerorgb-pipe/src/lib.rs:235`), a single `/usr/bin/zerorgb` binary keeps wire protocol lockstep and avoids duplicating `std`, `tokio`, `serde`, and `zerorgb-api` across two binaries. Proceeding with the merged binary requires the six conditions below:

1. **Cargo feature `daemon` (default-on) + `embed-ui` / `build.rs` placeholder**:
   - `apps/zerorgb-cli/Cargo.toml:14-22` currently depends only on `zerorgb-core`, `zerorgb-api`, `zerorgb-pipe`, `clap`, `serde`, `serde_json`, `tokio`, and `comfy-table` (yielding a `1,857,536`-byte `zerorgb.exe` vs `31,375,360`-byte `zerorgb-app.exe`).
   - Add `default = ["daemon"]` in `apps/zerorgb-cli/Cargo.toml` gating `zerorgb-runtime`, `zerorgb-service`, `zerorgb-http`, `zerorgb-mqtt`, `zerorgb-openrgb`, `zerorgb-store`, `tracing-subscriber`, `Cmd::Daemon`, and `CHILD_ARG` interception (daemon deps add embedded effect plugins `crates/zerorgb-plugin-host/src/effect/mod.rs:167-168`, Windows PawnIO modules `crates/zerorgb-transport/src/pawnio.rs:86-94,673`, `mlua`/`luau-jit`, `rumqttd`, and `zerorgb-display`).
   - Gate Phase 3 `rust-embed` SPA assets behind an `embed-ui` feature (or a `build.rs` placeholder when `apps/zerorgb/dist` is absent) so `cargo build -p zerorgb-cli` / `cargo test -p zerorgb-cli` in Rust-only CI (`.github/workflows/ci.yml:55-64`) never requires building the frontend.

2. **Hard prerequisite — capture & media dependencies behind Cargo features in `zerorgb-runtime`**:
   - `crates/zerorgb-runtime/Cargo.toml:62-64` unconditionally links `gstreamer`, `gstreamer-app`, and `gstreamer-video` on Linux (pulling `libgstreamer-1.0`, `libgstapp-1.0`, `libgstvideo-1.0`, `libglib-2.0`, `libgobject-2.0`, `libgio-2.0` per `Cargo.lock:2304-2481`), alongside `ashpd` (`Cargo.toml:59`), `pulseaudio` (`Cargo.toml:66`), and `x11rb` (`Cargo.toml:68`). If `gstreamer*` stayed linked into `zerorgb`, even `zerorgb status` would fail at `ld.so` load time on minimal headless Linux hosts without GStreamer.
   - On Windows, `crates/zerorgb-runtime/Cargo.toml:42-55` imports `d3d11`/`dxgi` (`crates/zerorgb-runtime/src/screen/windows.rs:18-35`) and Media Foundation (`crates/zerorgb-runtime/src/h264/windows.rs:14-35,58`), which fail on Windows Server Core or N editions without the Media Feature Pack.
   - Gate all Linux (`gstreamer*`, `ashpd`, `pulseaudio`, `x11rb`) and Windows (DXGI / Media Foundation) capture/transcode modules behind features in `zerorgb-runtime` that `zerorgb-cli` disables (`default-features = false`). Linux CI must verify `ldd target/release/zerorgb` contains no `libgstreamer`, `libglib`, `libgtk`, or `libwebkit`.

3. **Synchronous `fn main()` with strict lazy initialization**:
   - Remove `#[tokio::main(flavor = "current_thread")]` (`apps/zerorgb-cli/src/main.rs:265`) and defer `PipeClient::connect` (`main.rs:306-308`):
     1. First line of synchronous `fn main()`: under `#[cfg(feature = "daemon")]`, intercept `std::env::args_os().nth(1).is_some_and(|a| a == zerorgb_mqtt::broker::CHILD_ARG)` (`crates/zerorgb-mqtt/src/broker.rs:38,420-425`) and call `std::process::exit(zerorgb_mqtt::broker::run_child())` **before** `Cli::parse()` (`main.rs:32-33`), `tracing-subscriber`, or Tokio. (`run_child()` starts its own multi-thread runtime at `broker.rs:146-150` — nesting inside `#[tokio::main]` panics — and writes JSON-lines IPC to `stdout` at `broker.rs:116-127`, which stdout logging would corrupt.) Using `nth(1)` prevents client arguments from ever triggering broker mode (tighter than `args().any(...)` in `apps/zerorgb/src-tauri/src/lib.rs:78`).
     2. Run `Cli::parse()`. Keep global `--pipe` (`main.rs:29-31`) for both client and daemon bind override; disallow `--json` (`main.rs:27`) on `daemon` (via `conflicts_with` or making `--json` non-global).
     3. Branch on `cli.cmd`:
        - `Cmd::Daemon` → initialize `tracing-subscriber` and build `tokio::runtime::Builder::new_multi_thread().enable_all()` (with `tokio` `signal` feature; keep OS-specific daemon code in `platform/{mod,linux,windows}.rs` to pass `tools/check-platform-cfg.sh:21-38` enforced by `.github/workflows/ci.yml:80`).
        - Client commands → build a `current_thread` Tokio runtime, connect `PipeClient` lazily, and distinguish `io::ErrorKind::PermissionDenied` from `CliError::NotRunning` (`main.rs:258-308`) with an actionable error message and distinct exit code/hint.

4. **`AppPaths` supplies `plugin_dirs` and `bin_dir` (no `/usr/bin/plugins` assumptions)**:
   - `RuntimeConfig::from_env()` (`crates/zerorgb-runtime/src/lib.rs:124-131`) and `StoreConfig::from_env()` (`crates/zerorgb-store/src/store.rs:92-94`) prepend `<exe_dir>/plugins`, and `html_sidecar::sibling_engine_path()` (`crates/zerorgb-runtime/src/html_sidecar.rs:102-107`) checks `<exe_dir>/zerorgb-html-renderer`.
   - Under `/usr/bin/zerorgb`, `zerorgb daemon` must pass explicit `AppPaths` (from `--config-dir` or systemd `StateDirectory`) into `RuntimeConfig`, `StoreConfig`, and `HtmlSidecar`, never relying on `/usr/bin/plugins` (note `html_engine_download` at `apps/zerorgb/src-tauri/src/commands/html_widgets.rs:552-567` already falls back to `local_engine_dir()` when `<exe_dir>` is not writable).

5. **Packaging (Windows client-only desktop bundles vs Linux `zerorgb-headless`)**:
   - **Windows**: `.github/workflows/release.yml:108-116` bundles both `zerorgb-app.exe` and `zerorgb.exe` into `portable.zip` and ships `zerorgb.exe` in `cli.zip`. Until Phase 4, Windows desktop installer, `portable.zip`, and `cli.zip` continue building `zerorgb.exe` with `--no-default-features` (client-only, ~1.86 MB) to avoid duplicating the runtime/Luau/rumqttd/SPA inside `portable.zip`. `apps/zerorgb-cli/src/main.rs` must remain a console-subsystem binary (no `windows_subsystem = "windows"`, unlike `apps/zerorgb/src-tauri/src/main.rs:2`).
   - **Linux**: Desktop `.deb`/`.rpm` (`apps/zerorgb/src-tauri/tauri.linux.conf.json:14-31`) depends on `libxdo3` / GStreamer / GTK / WebKitGTK and installs `/usr/lib/udev/rules.d/60-zerorgb.rules` and `/usr/lib/modules-load.d/zerorgb.conf`. Headless Linux ships a separate `zerorgb-headless` package (`/usr/bin/zerorgb` built with `daemon`, systemd unit `ExecStart=/usr/bin/zerorgb daemon`, group-accessible udev rules, `modules-load.conf`) declaring `Conflicts:` with the desktop package (`zerorgb`), enforcing the single-owner device invariant and preventing file collisions on udev/modules-load files.

6. **Windows named pipe ACL for elevated `zerorgb daemon` (Phase 2)**:
   - `crates/zerorgb-pipe/src/lib.rs:150-154` creates the Windows named pipe using `ServerOptions::new().create(pipe_name)` with the default security descriptor. When `zerorgb daemon` runs elevated (required for PawnIO SMBus/RAM/sensors on Windows), an interactive unelevated `zerorgb` CLI client receives `ERROR_ACCESS_DENIED` (which `main.rs:306-308` currently collapses into `CliError::NotRunning`).
   - In Phase 2, update Windows pipe creation (`crates/zerorgb-pipe/src/lib.rs`) with an explicit security descriptor / DACL granting access to the interactive user SID (in addition to Administrators/SYSTEM), and surface `PermissionDenied` separately in `apps/zerorgb-cli`.
