import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { TFunction } from "i18next";
import i18n from "@/lib/i18n";
import type {
  AdminAutostartStatus,
  ApiError,
  AutoProfileConfig,
  CanvasLayer,
  Command,
  SavedCanvasDesign,
  SavedCanvasSummary,
  DeviceSnapshot,
  BrokerStatus,
  DiscoveredMqttLight,
  HttpApiConfig,
  HttpApiInfo,
  HttpApiStatus,
  InstallPawnioResult,
  DisplayMode,
  EffectDescriptor,
  FitMode,
  ForegroundHelper,
  MqttConfig,
  MqttStatus,
  Onboarding,
  OnboardingView,
  OpenRgbClient,
  OpenRgbConfig,
  OpenRgbInfo,
  OpenRgbStatus,
  PlatformCapabilities,
  PluginSummary,
  AppUpdateInfo,
  AppUpdateProgress,
  AvailableUpdate,
  StoreEntry,
  StoreIndexView,
  StoreInstalled,
  StoreSettings,
  StoreSettingsView,
  StoreUpdate,
  InstallDesignOutcome,
  ImportedDesignResult,
  ImportedPackageSummary,
  LocalDesignSummary,
  ProfileMeta,
  ProfilesPayload,
  Query,
  Response,
  SensorSourceStatus,
  SourceList,
  DisplayOption,
  SystemSensorInfo,
  ZerorgbEvent,
} from "@/types/api";

export const EVENT_NAME = "zerorgb://event";
export const PROFILES_EVENT = "zerorgb://profiles";
export const MQTT_STATUS_EVENT = "zerorgb://mqtt-status";
export const MQTT_DISCOVERED_EVENT = "zerorgb://mqtt-discovered";
export const MQTT_BROKER_EVENT = "zerorgb://mqtt-broker";

export function formatApiError(err: unknown, translate: TFunction = i18n.t.bind(i18n)): string {
  if (err && typeof err === "object" && "message" in err) {
    const api = err as Partial<ApiError>;
    const message = typeof api.message === "string" ? api.message : "";
    if (typeof api.key === "string" && api.key.length > 0) {
      const translated = translate(api.key, {
        ...api.params,
        detail: api.params?.detail ?? message,
        defaultValue: "",
      });
      if (translated && translated !== api.key) return translated;
    }
    if (typeof api.code === "string" && api.code.length > 0) {
      const codeKey = `errors.code.${api.code}`;
      const translated = translate(codeKey, { detail: message, defaultValue: "" });
      if (translated && translated !== codeKey) return translated;
    }
    return message;
  }
  return String(err);
}

export interface FormattedMessage {
  text: string;
  detail?: string;
}

export type AlertPayload = Extract<ZerorgbEvent, { event: "alert" }>["data"];

export function formatAlert(alert: AlertPayload, translate: TFunction = i18n.t.bind(i18n)): FormattedMessage {
  if (typeof alert.key === "string" && alert.key.length > 0) {
    const translated = translate(alert.key, {
      ...alert.params,
      defaultValue: "",
    });
    if (translated && translated !== alert.key) {
      const extraError = alert.params?.error;
      const rawDetail =
        extraError && !alert.message.includes(extraError)
          ? alert.message !== translated
            ? `${alert.message}\n${extraError}`
            : extraError
          : alert.message !== translated
            ? alert.message
            : undefined;
      return rawDetail ? { text: translated, detail: rawDetail } : { text: translated };
    }
  }
  return { text: alert.message };
}

export function formatBrokerError(broker: BrokerStatus, translate: TFunction = i18n.t.bind(i18n)): string | null {
  if (!broker.error) return null;
  if (typeof broker.error_key === "string" && broker.error_key.length > 0) {
    const translated = translate(broker.error_key, {
      ...broker.error_params,
      detail: broker.error,
      defaultValue: "",
    });
    if (translated && translated !== broker.error_key) return translated;
  }
  return broker.error;
}

export function formatApiErrorWithDetail(err: unknown, translate: TFunction = i18n.t.bind(i18n)): FormattedMessage {
  const text = formatApiError(err, translate);
  if (err && typeof err === "object" && "message" in err) {
    const raw = (err as Partial<ApiError>).message;
    if (typeof raw === "string" && raw.length > 0 && raw !== text) {
      return { text, detail: raw };
    }
  }
  return { text };
}

export function errorMessage(e: unknown): string {
  return formatApiError(e);
}

export function apiErrorKey(err: unknown): string | undefined {
  if (err && typeof err === "object" && "key" in err) {
    const key = (err as Partial<ApiError>).key;
    return typeof key === "string" && key.length > 0 ? key : undefined;
  }
  return undefined;
}

export const query = (q: Query) => invoke<Response>("query", { q });
export const execute = (cmd: Command) => invoke<void>("execute", { cmd });
export const startupError = () => invoke<string | null>("startup_error");

/** Colours the device shows for the keys of a zone (hex, one per LED), read from the hardware; null when it cannot say. */
export const readZoneColors = (device: string, zone: string) =>
  invoke<string[] | null>("read_zone_colors", { device, zone });

/** Data-URL PNG preview of what a screen will show (runtime pipeline, first GIF frame). */
export const displayPreview = (
  device: string,
  display: string,
  path: string,
  fit: FitMode,
  rotation: number,
  mode?: DisplayMode,
  maxEdge?: number,
) =>
  invoke<string>("display_preview", {
    device,
    display,
    path,
    fit,
    rotation,
    mode: mode ?? null,
    maxEdge: maxEdge ?? null,
  });

export async function fetchDevices(): Promise<DeviceSnapshot[]> {
  const r = await query({ query: "devices" });
  return r.kind === "devices" ? r.data : [];
}
export async function fetchEffects(): Promise<EffectDescriptor[]> {
  const r = await query({ query: "effects" });
  return r.kind === "effects" ? r.data : [];
}
export async function fetchPlugins(): Promise<PluginSummary[]> {
  const r = await query({ query: "plugins" });
  return r.kind === "plugins" ? r.data : [];
}

export async function fetchSensors(): Promise<SystemSensorInfo[]> {
  const r = await query({ query: "sensors" });
  return r.kind === "sensors" ? r.data : [];
}

export async function fetchSensorStatus(): Promise<SensorSourceStatus[]> {
  const r = await query({ query: "sensor_status" });
  return r.kind === "sensor_status" ? r.data : [];
}

export async function fetchSources(): Promise<SourceList> {
  const r = await query({ query: "sources" });
  return r.kind === "sources" ? r.data : { displays: [], audio_devices: [] };
}

export function onEvent(cb: (ev: ZerorgbEvent) => void): Promise<UnlistenFn> {
  return listen<ZerorgbEvent>(EVENT_NAME, (e) => cb(e.payload));
}

export function onProfiles(cb: (p: ProfilesPayload) => void): Promise<UnlistenFn> {
  return listen<ProfilesPayload>(PROFILES_EVENT, (e) => cb(e.payload));
}

// ---- profiles & config ----
export const profileList = () => invoke<ProfileMeta[]>("profile_list");
export const profileActive = () => invoke<string | null>("profile_active");
export const profileSave = (name: string, id: string | null) => invoke<ProfileMeta>("profile_save", { name, id });
export const profileApply = (id: string) => invoke<void>("profile_apply", { id });
export const profileRename = (id: string, name: string) => invoke<ProfileMeta>("profile_rename", { id, name });
export const profileDelete = (id: string) => invoke<void>("profile_delete", { id });
export const profileImport = (path: string) => invoke<ProfileMeta>("profile_import", { path });
export const profileExport = (id: string, path: string) => invoke<void>("profile_export", { id, path });
export const configImport = (path: string) => invoke<void>("config_import", { path });
export const configExport = (path: string) => invoke<void>("config_export", { path });

// ---- local http api ----
export const HTTP_API_STATUS_EVENT = "zerorgb://http-status";
export const getHttpApi = () => invoke<HttpApiInfo>("get_http_api");
export const setHttpApiConfig = (config: HttpApiConfig) => invoke<HttpApiInfo>("set_http_api_config", { config });
export const regenerateHttpToken = () => invoke<string>("regenerate_http_token");
export const getHttpApiStatus = () => invoke<HttpApiStatus>("get_http_api_status");

export function onHttpApiStatus(cb: (s: HttpApiStatus) => void): Promise<UnlistenFn> {
  return listen<HttpApiStatus>(HTTP_API_STATUS_EVENT, (e) => cb(e.payload));
}

// ---- mqtt ----
export const getMqttConfig = () => invoke<MqttConfig>("get_mqtt_config");
export const setMqttConfig = (config: MqttConfig) => invoke<MqttConfig>("set_mqtt_config", { config });
export const getMqttStatus = () => invoke<MqttStatus>("get_mqtt_status");
export const getMqttBrokerStatus = () => invoke<BrokerStatus>("get_mqtt_broker_status");
export const testMqttConnection = (config: MqttConfig) => invoke<void>("test_mqtt_connection", { config });
export const getDiscoveredMqttLights = () => invoke<DiscoveredMqttLight[]>("get_discovered_mqtt_lights");
export const scanMqttMdns = () => invoke<void>("scan_mqtt_mdns");
/** Validate, enable, save and connect with `config`, then re-request discovery. */
export const scanMqtt = (config: MqttConfig) => invoke<MqttConfig>("scan_mqtt", { config });
export const getMqttSubscriptions = () => invoke<string[]>("get_mqtt_subscriptions");

export function onMqttBroker(cb: (s: BrokerStatus) => void): Promise<UnlistenFn> {
  return listen<BrokerStatus>(MQTT_BROKER_EVENT, (e) => cb(e.payload));
}

export function onMqttStatus(cb: (s: MqttStatus) => void): Promise<UnlistenFn> {
  return listen<MqttStatus>(MQTT_STATUS_EVENT, (e) => cb(e.payload));
}

export function onMqttDiscovered(cb: (list: DiscoveredMqttLight[]) => void): Promise<UnlistenFn> {
  return listen<DiscoveredMqttLight[]>(MQTT_DISCOVERED_EVENT, (e) => cb(e.payload));
}

// ---- openrgb compatible server ----
export const OPENRGB_STATUS_EVENT = "zerorgb://openrgb-status";
export const OPENRGB_CLIENTS_EVENT = "zerorgb://openrgb-clients";
export const getOpenRgbServer = () => invoke<OpenRgbInfo>("get_openrgb_server");
export const setOpenRgbServerConfig = (config: OpenRgbConfig) =>
  invoke<OpenRgbInfo>("set_openrgb_server_config", { config });

export function onOpenRgbStatus(cb: (s: OpenRgbStatus) => void): Promise<UnlistenFn> {
  return listen<OpenRgbStatus>(OPENRGB_STATUS_EVENT, (e) => cb(e.payload));
}

export function onOpenRgbClients(cb: (list: OpenRgbClient[]) => void): Promise<UnlistenFn> {
  return listen<OpenRgbClient[]>(OPENRGB_CLIENTS_EVENT, (e) => cb(e.payload));
}

// ---- plugin store + app updates ----
export const STORE_EVENT = "zerorgb://store";
export const APP_UPDATE_EVENT = "zerorgb://app-update";
export const APP_UPDATE_AVAILABLE_EVENT = "zerorgb://app-update-available";

/** `refresh = false` reads the verified cache (`errors.store.not_found` when empty). */
export const storeIndex = (refresh: boolean) => invoke<StoreIndexView>("store_index", { refresh });
export const storeUpdates = () => invoke<StoreUpdate[]>("store_updates");
export const storeRecommendations = () => invoke<{ entry: StoreEntry }[]>("store_recommendations");
export const storeInstall = (id: string) => invoke<{ id: string; version: string }>("store_install", { id });
export const storeUninstall = (id: string) => invoke<void>("store_uninstall", { id });
export const storeInstallWidget = (id: string) =>
  invoke<{ id: string; version: string }>("store_install_widget", { id });
export const storeUninstallWidget = (id: string) => invoke<void>("store_uninstall_widget", { id });
export const storeInstallDesign = (id: string) => invoke<InstallDesignOutcome>("store_install_design", { id });
export const storeUninstallDesign = (id: string) => invoke<void>("store_uninstall_design", { id });
export const storeInstalled = () => invoke<StoreInstalled[]>("store_installed");
export const listLocalDesigns = () => invoke<LocalDesignSummary[]>("list_local_designs");
export const importDesignZip = (zipPath: string) => invoke<ImportedDesignResult>("import_design_zip", { zipPath });
export const importPackageZip = (zipPath: string) => invoke<ImportedPackageSummary>("import_package_zip", { zipPath });
export const storeGetSettings = () => invoke<StoreSettingsView>("store_get_settings");
export const storeSetSettings = (settings: StoreSettings) => invoke<void>("store_set_settings", { settings });

export const appUpdateInfo = () => invoke<AppUpdateInfo>("app_update_info");
export const appUpdateCheck = () => invoke<AvailableUpdate | null>("app_update_check");
export const appUpdateDownload = () => invoke<AvailableUpdate>("app_update_download");
export const appUpdateInstall = () => invoke<void>("app_update_install");
export const appUpdateSkip = (version: string | null) => invoke<void>("app_update_skip", { version });

export function onStoreEvent(cb: (p: { updates: number; recommendations: number }) => void): Promise<UnlistenFn> {
  return listen<{ updates: number; recommendations: number }>(STORE_EVENT, (e) => cb(e.payload));
}
export function onAppUpdateProgress(cb: (p: AppUpdateProgress) => void): Promise<UnlistenFn> {
  return listen<AppUpdateProgress>(APP_UPDATE_EVENT, (e) => cb(e.payload));
}
export function onAppUpdateAvailable(cb: (u: AvailableUpdate) => void): Promise<UnlistenFn> {
  return listen<AvailableUpdate>(APP_UPDATE_AVAILABLE_EVENT, (e) => cb(e.payload));
}

export const getLogDir = () => invoke<string>("log_dir");
export const openLogDir = () => invoke<void>("open_log_dir");

export interface AppSettings {
  version: number;
  saved_colors: string[];
  recent_colors: string[];
  [extra: string]: unknown;
}
export const getOnboarding = () => invoke<OnboardingView>("get_onboarding");
export const setOnboarding = (onboarding: Onboarding) => invoke<void>("set_onboarding", { onboarding });
export const getAppSettings = () => invoke<AppSettings>("get_app_settings");
export const updateAppSettings = (settings: AppSettings) => invoke<AppSettings>("update_app_settings", { settings });
export const getAutoProfileConfig = () => invoke<AutoProfileConfig>("get_auto_profile_config");
export const setAutoProfileConfig = (config: AutoProfileConfig) =>
  invoke<AutoProfileConfig>("set_auto_profile_config", { config });
export const listRunningProcesses = () => invoke<string[]>("list_running_processes");
export const getPlatformCapabilities = () => invoke<PlatformCapabilities>("get_platform_capabilities");
export const getForegroundHelper = () => invoke<ForegroundHelper>("get_foreground_helper");
export const installForegroundHelper = () => invoke<ForegroundHelper>("install_foreground_helper");
export const configDirPath = () => invoke<string>("config_dir_path");
export const openConfigDir = () => invoke<void>("open_config_dir");

/** Opens the region picker overlay over `display`; resolves to `[x, y, w, h]` relative to it, or null if cancelled. */
export function pickRegion(display: DisplayOption): Promise<[number, number, number, number] | null> {
  return invoke("pick_region", { x: display.x, y: display.y, width: display.width, height: display.height });
}

export const listCanvases = () => invoke<SavedCanvasSummary[]>("list_canvases");
export const importCanvasAsset = (source: string) => invoke<string>("import_canvas_asset", { source });
export const saveCanvas = (design: SavedCanvasDesign) => invoke<SavedCanvasSummary>("save_canvas", { design });
export const renameCanvas = (id: string, name: string) => invoke<SavedCanvasSummary>("rename_canvas", { id, name });
export const duplicateCanvas = (id: string, newId: string, newName: string, updatedAt: number) =>
  invoke<SavedCanvasSummary>("duplicate_canvas", {
    id,
    newId,
    newName,
    updatedAt,
  });
export const exportCanvasZip = (id: string, zipPath: string) => invoke<void>("export_canvas_zip", { id, zipPath });
export const exportCanvasDataZip = (design: SavedCanvasDesign, zipPath: string) =>
  invoke<void>("export_canvas_data_zip", { design, zipPath });
export const exportDesignTemplateZip = (id: string, zipPath: string) =>
  invoke<void>("export_design_template_zip", { id, zipPath });
export const deleteCanvas = (id: string) => invoke<void>("delete_canvas", { id });
export const applyCanvasToScreen = (device: string, display: string, id: string) =>
  invoke<void>("apply_canvas_to_screen", { device, display, id });
export const previewWidgetSample = (layer: CanvasLayer, width: number, height: number) =>
  invoke<string>("preview_widget_sample", { layer, width, height });
export const previewDesignThumbnail = (args: {
  width: number;
  height: number;
  round: boolean;
  backgroundColor: string;
  background?: string | null;
  layers: CanvasLayer[];
  maxEdge?: number;
}) =>
  invoke<string>("preview_design_thumbnail", {
    width: args.width,
    height: args.height,
    round: args.round,
    backgroundColor: args.backgroundColor,
    background: args.background ?? null,
    layers: args.layers,
    maxEdge: args.maxEdge ?? null,
  });
export const getAdminAutostartStatus = () => invoke<AdminAutostartStatus>("get_admin_autostart_status");
export const setRunAsAdmin = (enabled: boolean) => invoke<AdminAutostartStatus>("set_run_as_admin", { enabled });
export const setAutostart = (enabled: boolean) => invoke<AdminAutostartStatus>("set_autostart", { enabled });
export const relaunchAsAdmin = () => invoke<void>("relaunch_as_admin");
export const installPawnio = () => invoke<InstallPawnioResult>("install_pawnio");
