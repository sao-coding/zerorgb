/**
 * TypeScript mirror of the zerorgb control-plane JSON (serde output).
 *
 * MUST be kept in sync by hand with:
 *   crates/zerorgb-api/src/lib.rs
 *   crates/zerorgb-core/src/{lighting.rs,fan.rs,device.rs,sensor.rs,color.rs,settings.rs,display.rs}
 * (Generation via ts-rs is a planned follow-up.)
 */

/** "#rrggbb" */
export type Rgb = string;
export type DeviceId = string;

// ---- core: lighting ----
export interface EffectParams {
  speed: number; // 0..=100
  brightness: number; // 0..=100
  colors: Rgb[];
  reverse: boolean;
  smoothness: number; // 1..=16, audio effects
  /** Values of a plugin effect's generic parameters, by `ParamSpec.key`. */
  values?: Record<string, ParamValue>;
}

/** Text per locale (`en`, `zh-TW`, `zh-CN`, ...); fall back to `en`. */
export type Localized = Record<string, string>;
export type ParamValue = string | number | boolean | null | ParamValue[] | { [key: string]: ParamValue };

export type ParamKind =
  | "slider"
  | "range"
  | "toggle"
  | "select"
  | "color"
  | "colors"
  | "display"
  | "rect"
  | "audio_source";

export interface ParamSpec {
  key: string;
  kind: ParamKind;
  label: Localized;
  group?: Localized;
  default: ParamValue;
  min?: number;
  max?: number;
  step?: number;
  options?: { value: ParamValue; label: Localized }[];
  min_count?: number;
  max_count?: number;
  depends_on?: { key: string; equals: ParamValue };
}

/** Present for plugin effects: localized texts and the parameter schema. */
export interface EffectMeta {
  plugin: string;
  names: Localized;
  descriptions: Localized;
  categories: Localized;
  icon?: string;
  replaces?: string[];
  params: ParamSpec[];
}

export interface DisplayOption {
  id: string;
  name: string;
  width: number;
  height: number;
  primary: boolean;
  /** Top-left corner on the virtual desktop (physical pixels). */
  x: number;
  y: number;
}
export interface AudioDeviceOption {
  id: string;
  name: string;
  default: boolean;
}
export interface SourceList {
  displays: DisplayOption[];
  audio_devices: AudioDeviceOption[];
}

export interface ZoneFlip {
  horizontal: boolean;
  vertical: boolean;
}

export type LightingMode =
  | { mode: "off" }
  | { mode: "static"; color: Rgb }
  | { mode: "effect"; effect: string; params?: Partial<EffectParams> }
  | { mode: "direct"; colors: Rgb[] };

export interface EffectDescriptor {
  id: string;
  name: string;
  color_count: number;
  uses_speed: boolean;
  uses_smoothness?: boolean;
  meta?: EffectMeta;
}

// ---- core: fan ----
export interface CurvePoint {
  temp_c: number;
  percent: number;
}
export interface FanCurve {
  sensor: string;
  points: CurvePoint[];
  fallback_percent?: number;
  hysteresis_c?: number;
}
/** `Curve` is a newtype variant, so its fields are flattened next to the tag. */
export type FanPolicy = { mode: "fixed"; percent: number } | ({ mode: "curve" } & FanCurve) | { mode: "hardware" };

// ---- core: settings ----
/** Serialized untagged: `true`, `60`, `"left"`. */
export type SettingValue = boolean | number | string;
export type DeviceSettings = Record<string, SettingValue>;
export type SettingKind =
  | { type: "bool" }
  | { type: "int"; min: number; max: number }
  | { type: "choice"; options: { value: string; name: string }[] }
  | { type: "text"; max_len: number };
export interface SettingDescriptor {
  key: string;
  name: string;
  description?: string | null;
  kind: SettingKind;
  default: SettingValue;
}

// ---- core: displays ----
export type FitMode = "cover" | "contain" | "stretch";
export type GaugeStyle = "ring" | "minimal";
export type PanelLayout = "dashboard" | "minimal_bar";
export type PanelWidgetKind = "ring" | "bar" | "clock" | "value";
export interface PanelWidget {
  kind?: PanelWidgetKind;
  /** Sensor key (ignored for clocks). */
  sensor?: string;
  label?: string | null;
  sublabel?: string | null;
  min?: number;
  max?: number;
  /** Per-widget accent override. */
  accent?: Rgb | null;
  accent_end?: Rgb | null;
}
export type TextAlign = "left" | "center" | "right";
export type FontFamily = "sans" | "condensed" | "mono" | "serif";
export interface TextStyle {
  font?: FontFamily;
  bold?: boolean;
  color?: Rgb;
}
export interface ValueSource {
  sensor: string;
  min?: number;
  max?: number;
  decimals?: number;
  /** Stretch min/max to the readings seen so far (panel cards). */
  auto_scale?: boolean;
}
export type Paint = { type: "solid"; color: Rgb } | { type: "gradient"; from: Rgb; to: Rgb };
export type RingStyle = "full" | "arc" | "minimal";
export type BarStyle = "stacked" | "inline";
export type ClockFormat = "hh_mm" | "hh_mm_ss" | "h12_mm";
export type DateFormat = "iso" | "dots" | "weekday" | "long";

export type CanvasLayerKind =
  | { type: "image"; path: string; fit?: FitMode }
  | { type: "text"; text: string; font_size?: number; color?: Rgb; align?: TextAlign }
  | {
      type: "sensor";
      sensor: string;
      format?: string | null;
      unit?: string | null;
      font_size?: number;
      color?: Rgb;
      align?: TextAlign;
    }
  | {
      type: "ring";
      source: ValueSource;
      style?: RingStyle;
      label?: string | null;
      unit?: string | null;
      fill: Paint;
      track: Rgb;
      thickness?: number;
      text?: TextStyle;
      card?: boolean;
    }
  | {
      type: "bar";
      source: ValueSource;
      style?: BarStyle;
      label?: string | null;
      unit?: string | null;
      fill: Paint;
      track: Rgb;
      text?: TextStyle;
      card?: boolean;
    }
  | {
      type: "value";
      source: ValueSource;
      label?: string | null;
      unit?: string | null;
      text?: TextStyle;
      accent?: Rgb | null;
      accent_end?: Rgb | null;
      card?: boolean;
    }
  | {
      type: "clock";
      format?: ClockFormat;
      text?: TextStyle;
      card?: boolean;
      accent?: Paint | null;
    }
  | {
      type: "date";
      format?: DateFormat;
      text?: TextStyle;
    }
  | {
      type: "html";
      widget: string;
      version?: string | null;
      params?: Record<string, ParamValue>;
    };

export interface SavedCanvasDesign {
  id: string;
  name: string;
  width: number;
  height: number;
  round: boolean;
  background_color: Rgb;
  /** Image or animated GIF path drawn dimmed behind the widgets. */
  background?: string | null;
  layers: CanvasLayer[];
  updated_at: number;
}

export interface SavedCanvasSummary extends SavedCanvasDesign {
  thumbnail_data_url?: string | null;
}
export interface CanvasLayer {
  id: string;
  kind: CanvasLayerKind;
  x: number;
  y: number;
  w: number;
  h: number;
  rotation?: number;
  opacity?: number;
  visible?: boolean;
  locked?: boolean;
}
export type DisplayMode =
  | { mode: "off" }
  | { mode: "color"; color: Rgb }
  | { mode: "media"; path: string; fit?: FitMode }
  | {
      mode: "gauge";
      // oxlint-disable-next-line typescript/no-redundant-type-constituents -- keeps editor completion for known styles
      style?: GaugeStyle | string;
      /** Sensor key from the sensor hub, e.g. "gpu0:temp". */
      sensor: string;
      label?: string | null;
      min?: number;
      max?: number;
      accent?: Rgb;
      background_color?: Rgb;
      /** Image or animated GIF path, dimmed behind the gauge. */
      background?: string | null;
      /** End color of the sweep gradient (null = derived from the accent). */
      accent_end?: Rgb | null;
      text_color?: Rgb;
      sublabel?: string | null;
    }
  | {
      mode: "panel";
      // oxlint-disable-next-line typescript/no-redundant-type-constituents -- keeps editor completion for known layouts
      layout?: PanelLayout | string;
      /** Ordered sensor keys for the layout slots (empty = defaults). */
      sensors?: string[];
      accent?: Rgb;
      background_color?: Rgb;
      background?: string | null;
      /** Free widget list; replaces layout + sensors when non-empty. */
      widgets?: PanelWidget[];
    }
  | {
      mode: "canvas";
      background_color?: Rgb;
      background?: string | null;
      layers: CanvasLayer[];
    };
export interface DisplayLayersCapability {
  overlay_max_fps: number;
  overlay_max_bytes?: number | null;
  h264?: boolean;
  h264_chunk_bytes?: number | null;
  h264_poll_ms?: number | null;
  default_enabled?: boolean;
}

export interface DisplayState {
  mode: DisplayMode;
  /** 0..=100 */
  brightness?: number;
  /** Clockwise: 0, 90, 180 or 270. */
  rotation?: number;
  /** Use hardware two-layer compositor when supported. Omitted = follow device default. */
  hardware_layers?: boolean | null;
}
export interface DisplayInfo {
  id: string;
  name: string;
  width: number;
  height: number;
  shape?: "rect" | "circle";
  format?: "jpeg" | "rgb888" | "rgb565_le";
  max_fps?: number;
  max_bytes?: number | null;
  has_brightness?: boolean;
  keepalive_ms?: number | null;
  /** Clockwise mounting offset (0/90/180/270) applied after the user's rotation. */
  rotation_offset?: number;
  /** Hardware two-layer compositor capability, if supported. */
  layers?: DisplayLayersCapability | null;
}

// ---- core: device ----
export type ZoneKind = { type: "linear" } | { type: "single" } | { type: "matrix"; width: number; height: number };

export type DeviceType =
  | "keyboard"
  | "mouse"
  | "fan"
  | "cooler"
  | "motherboard"
  | "gpu"
  | "ram"
  | "led_strip"
  | "display"
  | "other";

export interface ZoneInfo {
  id: string;
  name: string;
  led_count: number;
  kind?: ZoneKind;
  /** Effects the device runs by itself; ids start with "hw:". Selected via an `effect` mode. */
  hardware_effects?: EffectDescriptor[];
  /** Realtime frames end up as ONE colour for the whole zone (software effects are not per-LED). */
  realtime_whole?: boolean;
  /** Optional per-LED metadata (length == led_count); enables the per-key editor. */
  led_info?: LedInfo[];
  /** Zones sharing a group id can be targeted together. */
  group?: { id: string; name: string };
  /** Optional per-LED position on the screen the device sits around (length == led_count):
   * [x, y] normalized 0..1, x right, y down. Used by Screen Mirror. */
  positions?: [number, number][];
}
export interface LedInfo {
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface FanChannelInfo {
  id: string;
  name: string;
  has_rpm?: boolean;
  is_pump?: boolean;
  min_percent?: number;
  allow_zero?: boolean;
}
export interface SensorInfo {
  id: string;
  name: string;
  unit: "celsius" | "rpm" | "percent";
}
export type SensorUnit = "celsius" | "rpm" | "percent" | "watts" | "mhz" | "megabytes" | "other";
/** A system-wide sensor from the sensor hub (`Query::Sensors`). */
export interface SystemSensorInfo {
  /** e.g. "gpu0:temp", "system:cpu.load". */
  key: string;
  label: string;
  /** Provider id: "system", "nvml", ... */
  source: string;
  unit: SensorUnit;
  value: number;
}
/** Why a sensor source does or does not produce readings (`Query::SensorStatus`). */
export type SourceStatus =
  | { state: "ok" }
  | { state: "pawn_io_missing" }
  | { state: "not_elevated" }
  | { state: "unsupported" }
  | { state: "error"; detail: string };
export interface SensorSourceStatus {
  /** Provider id: "cpu" (CPU temperature), "mobo" (motherboard fans). */
  source: string;
  status: SourceStatus;
}
export interface DeviceInfo {
  id: DeviceId;
  name: string;
  vendor: string;
  plugin_id: string;
  /** What kind of device this is; used for its icon. */
  device_type?: DeviceType;
  zones: ZoneInfo[];
  fans: FanChannelInfo[];
  sensors: SensorInfo[];
  displays?: DisplayInfo[];
  settings?: SettingDescriptor[];
  max_fps: number;
}

export interface ColorCorrection {
  temperature_k: number; // 2000..=10000
  gain_r: number; // 0..=100
  gain_g: number; // 0..=100
  gain_b: number; // 0..=100
}

// ---- api ----
export type Origin = "ui" | "cli" | "api" | "mqtt" | "open_rgb" | "internal";

export type Target =
  | { type: "all" }
  | { type: "device"; device: DeviceId }
  | { type: "zone"; device: DeviceId; zone: string }
  | { type: "display"; device: DeviceId; display: string };

export type Command =
  | { cmd: "set_lighting"; target: Target; mode: LightingMode; ttl_secs?: number | null }
  | {
      cmd: "set_fan_policy";
      device: DeviceId;
      channel: string;
      policy: FanPolicy;
      ttl_secs?: number | null;
    }
  /** Measure the fans (motherboard headers only); `stop` ends a running measurement. */
  | { cmd: "calibrate_fans"; device: DeviceId; stop?: boolean }
  | { cmd: "set_display"; device: DeviceId; display: string; state: DisplayState; ttl_secs?: number | null }
  /** Merge `values` into the persisted ones; keys in `reset` return to their default. Recreates the driver. */
  | { cmd: "set_device_settings"; device: DeviceId; values?: DeviceSettings; reset?: string[] }
  | { cmd: "set_color_correction"; device: DeviceId; correction: ColorCorrection }
  | { cmd: "set_zone_flip"; device: DeviceId; flip: ZoneFlip }
  | { cmd: "clear_overrides"; target: Target }
  | { cmd: "rescan" }
  | { cmd: "reload_plugins" };

export type Query =
  | { query: "devices" }
  | { query: "effects" }
  | { query: "plugins" }
  | { query: "status" }
  | { query: "sensors" }
  | { query: "sensor_status" }
  | { query: "sources" }
  | { query: "motherboard_fans" };

export type DeviceStatus = { state: "online" } | { state: "error"; message: string };

export interface ZoneState {
  mode: LightingMode;
  overridden: boolean;
  uncorrectable?: boolean;
}
export interface FanState {
  policy: FanPolicy;
  overridden: boolean;
  percent: number | null;
  rpm: number | null;
  reason: string | null;
  /** This channel is being measured right now. */
  calibrating?: boolean;
}
export interface DisplayStatus {
  state: DisplayState;
  overridden: boolean;
}
export interface DeviceSnapshot {
  info: DeviceInfo;
  status: DeviceStatus;
  lighting: Record<string, ZoneState>;
  fans: Record<string, FanState>;
  /** Effective state per display id. */
  displays: Record<string, DisplayStatus>;
  /** Values the user chose (absent key = the descriptor's default). */
  settings: DeviceSettings;
  color_correction?: ColorCorrection;
  flip?: ZoneFlip;
}

export interface PluginSummary {
  id: string;
  name: string;
  version: string;
  api: string;
  permissions: string[];
  path: string;
  error: string | null;
}
export interface StatusInfo {
  version: string;
  uptime_secs: number;
  device_count: number;
  plugin_count: number;
  plugin_dirs: string[];
}

export interface MotherboardFan {
  channel: string;
  label: string | null;
  controllable: boolean;
  rpm: number | null;
  percent: number | null;
  manual: boolean | null;
  mode: number | null;
  /** Measured values; `null` before `calibrate_fans`. */
  responds: boolean | null;
  tachometer: string | null;
  min_percent: number | null;
  points: [percent: number, rpm: number][];
}
/** What is known about the motherboard's fan controller (`Query::MotherboardFans`). */
export interface MotherboardFans {
  vendor: string;
  board: string;
  bios_version: string;
  slots: { port: number; id: number; name: string | null; base: number | null }[];
  chip: string | null;
  /** Fan control was confirmed on a real board with this chip. */
  verified: boolean;
  second_firmware: boolean;
  error: string | null;
  fans: MotherboardFan[];
  /** All of it as Markdown, to paste into an issue. */
  text: string;
}

export type Response =
  | { kind: "devices"; data: DeviceSnapshot[] }
  | { kind: "effects"; data: EffectDescriptor[] }
  | { kind: "plugins"; data: PluginSummary[] }
  | { kind: "status"; data: StatusInfo }
  | { kind: "sensors"; data: SystemSensorInfo[] }
  | { kind: "sensor_status"; data: SensorSourceStatus[] }
  | { kind: "sources"; data: SourceList }
  | { kind: "motherboard_fans"; data: MotherboardFans };

export type AlertLevel = "info" | "warning" | "critical";

export type ZerorgbEvent =
  | { event: "device_added"; data: DeviceSnapshot }
  | { event: "device_removed"; data: { id: DeviceId } }
  | { event: "state_changed"; data: DeviceSnapshot }
  | { event: "fan_telemetry"; data: { device: DeviceId; channels: Record<string, FanState> } }
  | {
      event: "alert";
      data: {
        level: AlertLevel;
        message: string;
        key?: string;
        params?: Record<string, string>;
      };
    };

export type ErrorCode = "not_found" | "invalid_argument" | "unsupported" | "permission_denied" | "internal";
export interface ApiError {
  code: ErrorCode;
  message: string;
  key?: string;
  params?: Record<string, string>;
}

export type AutostartMethod = "none" | "registry" | "scheduled_task" | "desktop_entry";
export interface AdminAutostartStatus {
  is_elevated: boolean;
  run_as_admin: boolean;
  autostart_enabled: boolean;
  autostart_method: AutostartMethod;
}
export interface InstallPawnioResult {
  reboot_required: boolean;
}

// ---- profiles (情境) ----
export interface ProfileMeta {
  id: string;
  name: string;
  updated_at: number;
}
export interface ProfilesPayload {
  active: string | null;
  profiles: ProfileMeta[];
}

export interface AutoProfileRule {
  exe: string;
  profile_id: string;
}

/** State of the GNOME Shell extension that names the focused window (Linux only). */
/** What the operating system offers; settings for the rest are left out. */
export interface PlatformCapabilities {
  /** Run as administrator. */
  elevation: boolean;
  /** Some sensors and RAM lighting need the PawnIO driver. */
  pawnio: boolean;
  /** Auto-profile rules may need an extension of the desktop. */
  foreground_helper: boolean;
  /** Session lock/unlock detection is supported. */
  session_lock_watch: boolean;
}

export type ForegroundHelper = "unneeded" | "missing" | "relogin" | "active";

export interface AutoProfileConfig {
  rules: AutoProfileRule[];
  off_on_display_sleep: boolean;
  off_on_lock: boolean;
}

// ---- local http api ----
export interface HttpApiConfig {
  enabled: boolean;
  port: number;
  allow_lan: boolean;
  allowed_origins: string[];
}

export type HttpApiStatus =
  | { state: "disabled" }
  | { state: "listening"; addr: string }
  | { state: "error"; message: string };

export interface HttpApiInfo {
  config: HttpApiConfig;
  status: HttpApiStatus;
  token: string | null;
}

// ---- mqtt ----
export type MqttLightPreset = "ha_json" | "wled" | "tasmota" | "generic_template";

export interface MqttLightConfig {
  id: string;
  name: string;
  enabled: boolean;
  preset: MqttLightPreset;
  command_topic: string;
  state_topic?: string | null;
  payload_template?: string | null;
  max_hz: number;
  effects?: string[];
  brightness_scale?: number | null;
}

export type DiscoverySource = "zigbee2mqtt" | "tasmota" | "wled_mqtt" | "wled_mdns" | "mqtt_discovery";

export interface DiscoveredMqttLight {
  id: string;
  name: string;
  command_topic: string;
  state_topic?: string | null;
  preset: MqttLightPreset;
  source: DiscoverySource;
  effects?: string[];
  brightness_scale?: number | null;
  origin: string;
}

export type MqttMode = "external" | "built_in";

export interface BuiltinBrokerConfig {
  enabled: boolean;
  port: number;
  lan: boolean;
  username: string;
  password?: string | null;
}

export interface BrokerClient {
  client_id: string;
  /** Remote socket address as seen by the broker. */
  remote_addr: string;
  /** Unix time (seconds) when the broker accepted the connection. */
  connected_at: number;
}

export interface BrokerStatus {
  listening: boolean;
  port?: number | null;
  lan: boolean;
  clients: BrokerClient[];
  error?: string | null;
  error_key?: string | null;
  error_params?: Record<string, string> | null;
}

export interface MqttConfig {
  version?: number;
  enabled: boolean;
  mode: MqttMode;
  builtin: BuiltinBrokerConfig;
  host: string;
  port: number;
  username?: string | null;
  password?: string | null;
  tls: boolean;
  tls_allow_self_signed: boolean;
  client_id: string;
  zigbee2mqtt_base_topic: string;
  wled_topic_prefix: string;
  discovery_prefix: string;
  lights: MqttLightConfig[];
}

export type MqttStatus =
  | { state: "disconnected" }
  | { state: "connecting"; attempt: number; last_error?: string | null }
  | { state: "connected" }
  | { state: "error"; message: string };

// ---- openrgb compatible server ----
export interface OpenRgbConfig {
  enabled: boolean;
  port: number;
  allow_lan: boolean;
  keep_last_colors: boolean;
}

export type OpenRgbStatus =
  | { state: "disabled" }
  | { state: "listening"; addr: string }
  | { state: "error"; message: string };

export interface OpenRgbClient {
  id: number;
  name: string;
  addr: string;
  protocol_version: number;
}

export interface OpenRgbInfo {
  config: OpenRgbConfig;
  status: OpenRgbStatus;
  clients: OpenRgbClient[];
}

// ---- plugin store (crates/zerorgb-store, crates/zerorgb-service/src/store.rs) ----
export type PluginSource = "bundled" | "store" | "local";
export type StoreCompat =
  | { state: "ok" }
  | { state: "app_too_old"; min_app_version: string }
  | { state: "api_unsupported"; api: string };
export interface StoreMatchRule {
  display_name?: string;
  vid: number;
  pid: number | string;
  transport: "hid" | "usb" | "i2c" | "serial";
  usage_page?: number;
  usage?: number;
  interface?: number;
}
export interface StoreDeviceHint {
  name: string;
  vid: number;
  pid: number;
}
export interface StoreEntry {
  id: string;
  name: string;
  names?: Record<string, string>;
  version: string;
  api: string;
  license: string | null;
  permissions: string[];
  match: StoreMatchRule[];
  description?: Record<string, string>;
  min_app_version: string;
  url: string;
  sha256: string;
  size: number;
  content_hash: string;
  installed_version: string | null;
  /** Installed but the runtime could not load it. */
  broken: boolean;
  update_available: boolean;
  compat: StoreCompat;
  matched_devices: StoreDeviceHint[];
}
export type PackageKind = "plugin" | "widget" | "design";
export interface StoreWidgetSize {
  w: number;
  h: number;
}
export type DesignTarget = { width: number; height: number } | { aspect: string };
export interface DesignWidgetDep {
  id: string;
  version?: string | null;
}
export interface StoreWidgetEntry {
  id: string;
  name: string;
  names?: Record<string, string>;
  version: string;
  author: string;
  license: string;
  description?: Record<string, string>;
  tags: string[];
  default_size: StoreWidgetSize;
  min_size?: StoreWidgetSize | null;
  aspect?: number | null;
  fps?: number | null;
  min_app_version: string;
  preview_url?: string | null;
  url: string;
  sha256: string;
  size: number;
  content_hash: string;
  source: PluginSource | null;
  installed_version: string | null;
  update_available: boolean;
  compat: StoreCompat;
}
export interface StoreDesignEntry {
  id: string;
  name: string;
  names?: Record<string, string>;
  version: string;
  author: string;
  license: string;
  description?: Record<string, string>;
  targets: DesignTarget[];
  widgets: DesignWidgetDep[];
  min_app_version: string;
  preview_url?: string | null;
  url: string;
  sha256: string;
  size: number;
  content_hash: string;
  source: PluginSource | null;
  installed_version: string | null;
  update_available: boolean;
  compat: StoreCompat;
}
export interface LocalDesignSummary {
  id: string;
  name: string;
  version: string;
  author: string;
  license: string;
  targets: DesignTarget[];
  widgets: DesignWidgetDep[];
  source: PluginSource;
  thumbnail_data_url?: string | null;
}
export interface InstallDesignOutcome {
  design: { id: string; version: string };
  installed_widgets: string[];
  skipped_local_widgets: string[];
}
export interface ImportedDesignResult {
  id: string;
  name: string;
  imported_widgets: string[];
  skipped_local_widgets: string[];
}
export interface ImportedPackageSummary {
  kind: "widget" | "design";
  id: string;
  name: string;
}
export interface StoreUpdate {
  kind?: PackageKind;
  id: string;
  name: string;
  installed_version: string;
  available_version: string;
  compat: StoreCompat;
}
export interface StoreIndexView {
  generated_at: string;
  fetched_from_cache: boolean;
  refresh_error: string | null;
  entries: StoreEntry[];
  widgets?: StoreWidgetEntry[];
  designs?: StoreDesignEntry[];
  recommendations: { entry: StoreEntry }[];
  updates: StoreUpdate[];
}
export interface StoreInstalled {
  id: string;
  version: string;
  source: PluginSource;
  path: string;
  error: boolean;
  can_uninstall: boolean;
}
export interface StoreSettings {
  check_updates_on_startup: boolean;
  index_url: string | null;
  auto_check_app_updates: boolean;
}
export interface StoreSettingsView extends StoreSettings {
  default_index_url: string;
  /** False while the app embeds the placeholder index key. */
  configured: boolean;
}
export interface AppUpdateInfo {
  current_version: string;
  portable: boolean;
  /** False while tauri.conf.json still has the placeholder updater key. */
  configured: boolean;
  releases_url: string;
  skipped_version: string | null;
}
export interface AvailableUpdate {
  version: string;
  current_version: string;
  notes: string | null;
  date: string | null;
  release_url: string;
  downloaded: boolean;
}
export interface AppUpdateProgress {
  downloaded: number;
  total: number | null;
}

export type OnboardingStep = "detect" | "plugins" | "finish";
export interface Onboarding {
  completed: boolean;
  step: OnboardingStep;
}
export interface OnboardingView extends Onboarding {
  /** The app was started with `--minimized`. */
  minimized: boolean;
}
export interface DaemonStatus {
  ready: boolean;
  starting: boolean;
  startup_error: string | null;
}
