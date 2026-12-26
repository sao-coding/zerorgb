//! `DeviceDriver` backed by one sandboxed Luau VM.

use crate::vm::{fast_budget, optional_fn, ModuleMap, Vm, SLOW_BUDGET};
use mlua::{AnyUserData, Buffer, Function, Lua, LuaSerdeExt, Table, Value};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use zerorgb_core::device::HARDWARE_EFFECT_PREFIX;
use zerorgb_core::display::{
    DisplayInfo, DisplayLayersCapability, DisplayShape, EncodedImage, ImageFormat,
};
use zerorgb_core::lighting::{EffectDescriptor, LightingMode};
use zerorgb_core::sensor::SensorUnit;
use zerorgb_core::settings::{
    DeviceSettings, SettingDescriptor, SettingKind, SettingOption, SettingValue,
};
use zerorgb_core::transport::TransportInfo;
use zerorgb_core::{
    DeviceDriver, DeviceId, DeviceInfo, DeviceType, Error, FanChannelInfo, LedInfo, LightingFrame,
    OpenedEndpoint, Result, Rgb, SensorInfo, ZoneGroup, ZoneInfo, ZoneKind, PRIMARY_ROLE,
};

/// Table returned by `probe(dev, companions, settings)`.
#[derive(Debug, Deserialize)]
struct Descriptor {
    name: Option<String>,
    #[serde(default)]
    vendor: String,
    max_fps: Option<u32>,
    /// One of the `DeviceType` snake_case names.
    #[serde(default)]
    device_type: Option<String>,
    #[serde(default)]
    zones: Vec<ZoneDesc>,
    #[serde(default)]
    fans: Vec<FanDesc>,
    #[serde(default)]
    sensors: Vec<SensorDesc>,
    #[serde(default)]
    displays: Vec<DisplayDesc>,
    #[serde(default)]
    settings: Vec<SettingDesc>,
}

#[derive(Debug, Deserialize)]
struct ZoneDesc {
    id: String,
    name: Option<String>,
    leds: u32,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    hardware_effects: Vec<HwEffectDesc>,
    /// Realtime frames can only show one colour for the whole zone.
    #[serde(default)]
    realtime_whole: bool,
    #[serde(default)]
    led_info: Vec<LedInfoDesc>,
    #[serde(default)]
    group: Option<ZoneGroupDesc>,
    /// `{ {x, y}, ... }`, one per LED, normalized 0..=1 (x right, y down).
    #[serde(default)]
    positions: Option<Vec<[f32; 2]>>,
}

#[derive(Debug, Deserialize)]
struct ZoneGroupDesc {
    id: String,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LedInfoDesc {
    name: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug, Deserialize)]
struct HwEffectDesc {
    id: String,
    name: Option<String>,
    /// Palette colors the effect uses (0 = none).
    #[serde(default)]
    colors: u8,
    /// Whether the effect honors `params.speed`.
    #[serde(default)]
    speed: bool,
}

#[derive(Debug, Deserialize)]
struct FanDesc {
    id: String,
    name: Option<String>,
    #[serde(default)]
    rpm: bool,
    #[serde(default)]
    pump: bool,
    #[serde(default)]
    min_percent: u8,
    #[serde(default)]
    allow_zero: bool,
}

#[derive(Debug, Deserialize)]
struct SensorDesc {
    id: String,
    name: Option<String>,
    unit: SensorUnit,
}

#[derive(Debug, Deserialize)]
struct DisplayDesc {
    id: String,
    name: Option<String>,
    width: u32,
    height: u32,
    #[serde(default)]
    shape: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    max_fps: Option<u32>,
    #[serde(default)]
    max_bytes: Option<u32>,
    #[serde(default)]
    brightness: bool,
    #[serde(default)]
    keepalive_ms: Option<u32>,
    #[serde(default)]
    rotation: u16,
    #[serde(default)]
    layers: Option<DisplayLayersDesc>,
}

#[derive(Debug, Deserialize)]
struct DisplayLayersDesc {
    overlay_max_fps: u32,
    #[serde(default)]
    overlay_max_bytes: Option<u32>,
    #[serde(default)]
    h264: bool,
    #[serde(default)]
    h264_chunk_bytes: Option<u32>,
    #[serde(default)]
    h264_poll_ms: Option<u32>,
    #[serde(default = "default_layers_enabled")]
    default_enabled: bool,
}

fn default_layers_enabled() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct SettingDesc {
    key: String,
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    min: Option<i64>,
    #[serde(default)]
    max: Option<i64>,
    #[serde(default)]
    options: Vec<SettingOptionDesc>,
    #[serde(default)]
    default: Option<SettingValue>,
}

#[derive(Debug, Deserialize)]
struct SettingOptionDesc {
    value: String,
    name: Option<String>,
}

/// Minimum budget of the `display` call.
const DISPLAY_BUDGET: Duration = Duration::from_millis(1000);
const MAX_DISPLAY_EDGE: u32 = 4096;
const MAX_DISPLAY_FPS: u32 = 60;
const MAX_LEDS_PER_ZONE: u32 = 65_536;
const MAX_H264_CHUNK_BYTES: u32 = 16 * 1024 * 1024;
const MIN_H264_POLL_MS: u32 = 10;
const MAX_H264_POLL_MS: u32 = 5_000;

fn bad(plugin: &str, msg: impl Into<String>) -> Error {
    Error::Plugin {
        plugin: plugin.to_owned(),
        message: msg.into(),
    }
}

fn check_unique<'a>(plugin: &str, what: &str, ids: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.is_empty() {
            return Err(bad(plugin, format!("probe: empty {what} id")));
        }
        if !seen.insert(id) {
            return Err(bad(plugin, format!("probe: duplicate {what} id {id:?}")));
        }
    }
    Ok(())
}

fn build_displays(plugin: &str, descs: Vec<DisplayDesc>) -> Result<Vec<DisplayInfo>> {
    let mut out = Vec::new();
    for d in descs {
        for (what, v) in [("width", d.width), ("height", d.height)] {
            if !(1..=MAX_DISPLAY_EDGE).contains(&v) {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: display {:?} has invalid {what} {v} (1..={MAX_DISPLAY_EDGE})",
                        d.id
                    ),
                ));
            }
        }
        let max_fps = d.max_fps.unwrap_or(20);
        if !(1..=MAX_DISPLAY_FPS).contains(&max_fps) {
            return Err(bad(
                plugin,
                format!(
                    "probe: display {:?} max_fps {max_fps} out of range 1..={MAX_DISPLAY_FPS}",
                    d.id
                ),
            ));
        }
        let shape = match d.shape.as_deref().unwrap_or("rect") {
            "rect" => DisplayShape::Rect,
            "circle" => DisplayShape::Circle,
            other => {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: display {:?} has unknown shape {other:?} (rect|circle)",
                        d.id
                    ),
                ))
            }
        };
        let format = match d.format.as_deref().unwrap_or("jpeg") {
            "jpeg" => ImageFormat::Jpeg,
            "rgb888" => ImageFormat::Rgb888,
            "rgb565le" => ImageFormat::Rgb565Le,
            other => {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: display {:?} has unknown format {other:?} (jpeg|rgb888|rgb565le)",
                        d.id
                    ),
                ))
            }
        };
        if d.max_bytes == Some(0) {
            return Err(bad(
                plugin,
                format!("probe: display {:?} max_bytes must be positive", d.id),
            ));
        }
        if d.keepalive_ms.is_some_and(|k| !(100..=60_000).contains(&k)) {
            return Err(bad(
                plugin,
                format!(
                    "probe: display {:?} keepalive_ms out of range 100..=60000",
                    d.id
                ),
            ));
        }
        if !matches!(d.rotation, 0 | 90 | 180 | 270) {
            return Err(bad(
                plugin,
                format!(
                    "probe: display {:?} rotation must be 0, 90, 180 or 270",
                    d.id
                ),
            ));
        }
        let layers = match d.layers {
            None => None,
            Some(l) => {
                if !(1..=MAX_DISPLAY_FPS).contains(&l.overlay_max_fps) {
                    return Err(bad(
                        plugin,
                        format!(
                            "probe: display {:?} overlay_max_fps {} out of range 1..={MAX_DISPLAY_FPS}",
                            d.id, l.overlay_max_fps
                        ),
                    ));
                }
                if l.overlay_max_bytes == Some(0) {
                    return Err(bad(
                        plugin,
                        format!(
                            "probe: display {:?} overlay_max_bytes must be positive",
                            d.id
                        ),
                    ));
                }
                if l.h264 {
                    let Some(chunk_bytes) = l.h264_chunk_bytes else {
                        return Err(bad(
                            plugin,
                            format!(
                                "probe: display {:?} h264 layers require h264_chunk_bytes",
                                d.id
                            ),
                        ));
                    };
                    if !(1..=MAX_H264_CHUNK_BYTES).contains(&chunk_bytes) {
                        return Err(bad(
                            plugin,
                            format!(
                                "probe: display {:?} h264_chunk_bytes out of range 1..={MAX_H264_CHUNK_BYTES}",
                                d.id
                            ),
                        ));
                    }
                    if l.h264_poll_ms
                        .is_some_and(|ms| !(MIN_H264_POLL_MS..=MAX_H264_POLL_MS).contains(&ms))
                    {
                        return Err(bad(
                            plugin,
                            format!(
                                "probe: display {:?} h264_poll_ms out of range {MIN_H264_POLL_MS}..={MAX_H264_POLL_MS}",
                                d.id
                            ),
                        ));
                    }
                } else if l.h264_chunk_bytes.is_some() || l.h264_poll_ms.is_some() {
                    return Err(bad(
                        plugin,
                        format!(
                            "probe: display {:?} declares h264_chunk_bytes or h264_poll_ms without h264 = true",
                            d.id
                        ),
                    ));
                }
                Some(DisplayLayersCapability {
                    overlay_max_fps: l.overlay_max_fps,
                    overlay_max_bytes: l.overlay_max_bytes,
                    h264: l.h264,
                    h264_chunk_bytes: l.h264_chunk_bytes,
                    h264_poll_ms: l.h264_poll_ms,
                    default_enabled: l.default_enabled,
                })
            }
        };
        out.push(DisplayInfo {
            name: d.name.unwrap_or_else(|| d.id.clone()),
            id: d.id,
            width: d.width,
            height: d.height,
            shape,
            format,
            max_fps,
            max_bytes: d.max_bytes,
            has_brightness: d.brightness,
            keepalive_ms: d.keepalive_ms,
            rotation_offset: d.rotation,
            layers,
        });
    }
    Ok(out)
}

fn build_settings(plugin: &str, descs: Vec<SettingDesc>) -> Result<Vec<SettingDescriptor>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for s in descs {
        let key = s.key;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(bad(
                plugin,
                format!("probe: setting key {key:?} must match [a-z0-9_]+"),
            ));
        }
        if !seen.insert(key.clone()) {
            return Err(bad(plugin, format!("probe: duplicate setting key {key:?}")));
        }
        let (kind, default) = match s.kind.as_str() {
            "bool" => (
                SettingKind::Bool,
                s.default.unwrap_or(SettingValue::Bool(false)),
            ),
            "int" => {
                let (Some(min), Some(max)) = (s.min, s.max) else {
                    return Err(bad(
                        plugin,
                        format!("probe: int setting {key:?} needs min and max (whole numbers)"),
                    ));
                };
                if min > max {
                    return Err(bad(
                        plugin,
                        format!("probe: int setting {key:?} has min > max"),
                    ));
                }
                let default = s.default.ok_or_else(|| {
                    bad(plugin, format!("probe: setting {key:?} needs a default"))
                })?;
                (SettingKind::Int { min, max }, default)
            }
            "choice" => {
                let mut values = HashSet::new();
                let mut options = Vec::new();
                for o in s.options {
                    if !values.insert(o.value.clone()) {
                        return Err(bad(
                            plugin,
                            format!("probe: setting {key:?} has duplicate option {:?}", o.value),
                        ));
                    }
                    options.push(SettingOption {
                        name: o.name.unwrap_or_else(|| o.value.clone()),
                        value: o.value,
                    });
                }
                if options.is_empty() {
                    return Err(bad(
                        plugin,
                        format!("probe: choice setting {key:?} needs options"),
                    ));
                }
                let default = s.default.ok_or_else(|| {
                    bad(plugin, format!("probe: setting {key:?} needs a default"))
                })?;
                (SettingKind::Choice { options }, default)
            }
            other => {
                return Err(bad(
                    plugin,
                    format!("probe: setting {key:?} has unknown type {other:?} (bool|int|choice)"),
                ))
            }
        };
        let descriptor = SettingDescriptor {
            name: s.name.unwrap_or_else(|| key.clone()),
            key,
            description: s.description,
            kind,
            default,
        };
        descriptor
            .validate(&descriptor.default)
            .map_err(|e| bad(plugin, format!("probe: invalid default: {e}")))?;
        out.push(descriptor);
    }
    Ok(out)
}

fn build_info(
    plugin: &str,
    primary: &TransportInfo,
    d: Descriptor,
    fallback_name: &str,
    state_key: Option<&str>,
) -> Result<DeviceInfo> {
    check_unique(plugin, "zone", d.zones.iter().map(|z| z.id.as_str()))?;
    check_unique(plugin, "fan", d.fans.iter().map(|f| f.id.as_str()))?;
    check_unique(plugin, "sensor", d.sensors.iter().map(|s| s.id.as_str()))?;
    check_unique(plugin, "display", d.displays.iter().map(|x| x.id.as_str()))?;
    let displays = build_displays(plugin, d.displays)?;
    let settings = build_settings(plugin, d.settings)?;

    let mut zones = Vec::new();
    for z in d.zones {
        if z.leds == 0 || z.leds > MAX_LEDS_PER_ZONE {
            return Err(bad(
                plugin,
                format!("probe: zone {:?} has invalid leds {}", z.id, z.leds),
            ));
        }
        let kind = match z.kind.as_deref().unwrap_or("linear") {
            "linear" => ZoneKind::Linear,
            "single" => ZoneKind::Single,
            "matrix" => {
                let (w, h) = (z.width.unwrap_or(0), z.height.unwrap_or(0));
                if w == 0 || h == 0 || w.checked_mul(h) != Some(z.leds) {
                    return Err(bad(
                        plugin,
                        format!("probe: matrix zone {:?} needs width*height == leds", z.id),
                    ));
                }
                ZoneKind::Matrix {
                    width: w,
                    height: h,
                }
            }
            other => {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: zone {:?} has unknown kind {other:?} (linear|single|matrix)",
                        z.id
                    ),
                ))
            }
        };
        let mut seen_fx = HashSet::new();
        let mut hardware_effects = Vec::new();
        for fx in z.hardware_effects {
            if !fx.id.starts_with(HARDWARE_EFFECT_PREFIX)
                || fx.id.len() == HARDWARE_EFFECT_PREFIX.len()
            {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: zone {:?}: hardware effect id {:?} must start with {HARDWARE_EFFECT_PREFIX:?} and name an effect",
                        z.id, fx.id
                    ),
                ));
            }
            if !seen_fx.insert(fx.id.clone()) {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: zone {:?}: duplicate hardware effect id {:?}",
                        z.id, fx.id
                    ),
                ));
            }
            hardware_effects.push(EffectDescriptor {
                meta: None,
                uses_smoothness: false,
                name: fx
                    .name
                    .unwrap_or_else(|| fx.id[HARDWARE_EFFECT_PREFIX.len()..].to_owned()),
                id: fx.id,
                color_count: fx.colors,
                uses_speed: fx.speed,
            });
        }
        if !z.led_info.is_empty() && z.led_info.len() != z.leds as usize {
            return Err(bad(
                plugin,
                format!(
                    "probe: zone {:?}: led_info has {} entries, leds is {}",
                    z.id,
                    z.led_info.len(),
                    z.leds
                ),
            ));
        }
        if z.led_info.iter().any(|l| {
            ![l.x, l.y, l.w, l.h].iter().all(|v| v.is_finite()) || l.w <= 0.0 || l.h <= 0.0
        }) {
            return Err(bad(
                plugin,
                format!(
                    "probe: zone {:?}: led_info needs finite x/y and positive w/h",
                    z.id
                ),
            ));
        }
        if let Some(p) = &z.positions {
            if p.len() != z.leds as usize {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: zone {:?}: positions has {} entries, leds is {}",
                        z.id,
                        p.len(),
                        z.leds
                    ),
                ));
            }
            if p.iter()
                .flatten()
                .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            {
                return Err(bad(
                    plugin,
                    format!(
                        "probe: zone {:?}: positions must be finite numbers within 0..=1",
                        z.id
                    ),
                ));
            }
        }
        let group = match z.group {
            None => None,
            Some(g) if g.id.is_empty() => {
                return Err(bad(
                    plugin,
                    format!("probe: zone {:?}: group needs a non-empty id", z.id),
                ))
            }
            Some(g) => Some(ZoneGroup {
                name: g.name.unwrap_or_else(|| g.id.clone()),
                id: g.id,
            }),
        };
        let led_info = z
            .led_info
            .into_iter()
            .map(|l| LedInfo {
                name: l.name,
                x: l.x,
                y: l.y,
                w: l.w,
                h: l.h,
            })
            .collect();
        zones.push(ZoneInfo {
            name: z.name.unwrap_or_else(|| z.id.clone()),
            id: z.id,
            led_count: z.leds,
            kind,
            hardware_effects,
            animation_upload: None,
            realtime_whole: z.realtime_whole,
            led_info,
            group,
            positions: z.positions,
        });
    }

    let mut fans = Vec::new();
    for f in d.fans {
        if f.min_percent > 100 {
            return Err(bad(
                plugin,
                format!("probe: fan {:?} min_percent > 100", f.id),
            ));
        }
        fans.push(FanChannelInfo {
            name: f.name.unwrap_or_else(|| f.id.clone()),
            id: f.id,
            has_rpm: f.rpm,
            is_pump: f.pump,
            min_percent: f.min_percent,
            allow_zero: f.allow_zero,
        });
    }

    let sensors = d
        .sensors
        .into_iter()
        .map(|s| SensorInfo {
            name: s.name.unwrap_or_else(|| s.id.clone()),
            id: s.id,
            unit: s.unit,
        })
        .collect();

    let max_fps = d.max_fps.unwrap_or(30);
    if !(1..=240).contains(&max_fps) {
        return Err(bad(
            plugin,
            format!("probe: max_fps {max_fps} out of range 1..=240"),
        ));
    }

    let device_type = match d.device_type.as_deref() {
        None => None,
        Some(name) => Some(DeviceType::from_name(name).ok_or_else(|| {
            bad(
                plugin,
                format!(
                    "probe: unknown device_type {name:?} (keyboard|mouse|fan|cooler|motherboard|gpu|ram|led_strip|display|other)"
                ),
            )
        })?),
    };

    let key = state_key.unwrap_or_else(|| {
        primary
            .serial_number()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| primary.path())
    });
    Ok(DeviceInfo {
        id: DeviceId::new(plugin, key),
        name: d.name.unwrap_or_else(|| fallback_name.to_owned()),
        vendor: d.vendor,
        plugin_id: plugin.to_owned(),
        device_type,
        zones,
        fans,
        sensors,
        displays,
        settings,
        max_fps,
    })
}

/// The compiled scripts of a plugin.
pub(crate) struct PluginCode<'a> {
    /// Entry file name (chunk name in error messages).
    pub entry: &'a str,
    /// Entry bytecode.
    pub bytecode: &'a [u8],
    /// Bytecode of the manifest's `modules`, served to `require`.
    pub modules: &'a ModuleMap,
    /// Companion roles declared `multiple = true`: the plugin sees `companions.<role>` as an array
    /// (possibly empty).
    pub multiple_roles: &'a [String],
    /// `state_key` of the matched rule: the device id key instead of serial / path.
    pub state_key: Option<&'a str>,
}

pub(crate) struct PluginDriver {
    info: DeviceInfo,
    vm: Vm,
    dev: AnyUserData,
    /// Time budget of `render`, `set_fan`, `read_fans`, `read_sensors`.
    fast: Duration,
    render_fn: Option<Function>,
    apply_mode_fn: Option<Function>,
    flush_fn: Option<Function>,
    set_fan_fn: Option<Function>,
    read_fans_fn: Option<Function>,
    read_sensors_fn: Option<Function>,
    read_direct_fn: Option<Function>,
    tick_fn: Option<Function>,
    shutdown_fn: Option<Function>,
    display_fn: Option<Function>,
    display_brightness_fn: Option<Function>,
    display_background_fn: Option<Function>,
    display_overlay_fn: Option<Function>,
    start_h264_fn: Option<Function>,
    push_h264_chunk_fn: Option<Function>,
    query_h264_buffer_fn: Option<Function>,
    stop_h264_fn: Option<Function>,
    /// Budget of `display` (frames can be ~100 KB): at least [`DISPLAY_BUDGET`].
    display_budget: Duration,
    /// Table passed to `render`; reused every frame.
    frame_table: Table,
    /// One reusable buffer per zone (3 bytes per LED).
    zone_buffers: HashMap<String, Buffer>,
    scratch: Vec<u8>,
    /// True after display buffers were allocated in the VM; cleared once a full GC runs.
    display_dirty: bool,
    last_display_at: Option<Instant>,
}

impl PluginDriver {
    /// Build a VM, run the entry bytecode, `probe` and `init`. `endpoints[0]` is the primary
    /// endpoint (role `main`); the others become the `companions` table.
    pub fn create(
        plugin: &str,
        plugin_name: &str,
        code: PluginCode<'_>,
        call_budget_ms: Option<u32>,
        endpoints: Vec<OpenedEndpoint>,
        settings: &DeviceSettings,
    ) -> Result<Self> {
        let mut endpoints = endpoints.into_iter();
        let primary = endpoints.next().ok_or_else(|| {
            Error::InvalidArgument("driver needs at least the primary endpoint".into())
        })?;
        if primary.role != PRIMARY_ROLE {
            return Err(Error::InvalidArgument(format!(
                "first endpoint must have role {PRIMARY_ROLE:?}, got {:?}",
                primary.role
            )));
        }
        let PluginCode {
            entry,
            bytecode,
            modules,
            multiple_roles,
            state_key,
        } = code;
        let vm = Vm::new(plugin, modules).map_err(|e| bad(plugin, format!("vm setup: {e}")))?;
        let setup = |e: mlua::Error| bad(plugin, format!("vm setup: {e}"));
        let primary_info = primary.info.clone();
        let dev = vm.make_dev(primary.handle, primary.info).map_err(setup)?;
        let companions = vm.lua.create_table().map_err(setup)?;
        for role in multiple_roles {
            companions
                .set(role.as_str(), vm.lua.create_table().map_err(setup)?)
                .map_err(setup)?;
        }
        for ep in endpoints {
            let multiple = multiple_roles.contains(&ep.role);
            if ep.role == PRIMARY_ROLE
                || (!multiple && companions.contains_key(ep.role.as_str()).map_err(setup)?)
            {
                return Err(Error::InvalidArgument(format!(
                    "duplicate endpoint role {:?}",
                    ep.role
                )));
            }
            let companion = vm.make_dev(ep.handle, ep.info).map_err(setup)?;
            if multiple {
                let list: Table = companions.get(ep.role.as_str()).map_err(setup)?;
                list.push(companion).map_err(setup)?;
            } else {
                companions.set(ep.role.as_str(), companion).map_err(setup)?;
            }
        }

        let module = vm
            .timed(SLOW_BUDGET, || {
                vm.lua
                    .load(bytecode)
                    .set_name(format!("={entry}"))
                    .set_mode(mlua::chunk::ChunkMode::Binary)
                    .eval::<Value>()
            })
            .map_err(|e| vm.map_err("load", &e))?;
        let Value::Table(module) = module else {
            return Err(bad(plugin, "entry script must `return` a module table"));
        };

        let probe = optional_fn(&module, "probe")
            .map_err(|e| vm.map_err("load", &e))?
            .ok_or_else(|| bad(plugin, "module has no `probe` function"))?;
        let settings_table = settings_to_lua(&vm.lua, settings).map_err(setup)?;
        let desc: Value = vm.call(
            "probe",
            SLOW_BUDGET,
            &probe,
            (&dev, &companions, &settings_table),
        )?;
        if matches!(desc, Value::Nil | Value::Boolean(false)) {
            return Err(Error::Unsupported(format!(
                "plugin {plugin} declined this device"
            )));
        }
        if !matches!(desc, Value::Table(_)) {
            return Err(bad(plugin, "probe must return a descriptor table or nil"));
        }
        let descriptor: Descriptor = vm
            .lua
            .from_value(desc)
            .map_err(|e| bad(plugin, format!("probe: invalid descriptor: {e}")))?;
        let fallback = primary_info
            .product()
            .filter(|s| !s.is_empty())
            .unwrap_or(plugin_name);
        let info = build_info(plugin, &primary_info, descriptor, fallback, state_key)?;
        let fast = fast_budget(info.max_fps, call_budget_ms);
        let display_budget = fast.max(DISPLAY_BUDGET);

        let opt = |name: &str| optional_fn(&module, name).map_err(|e| vm.map_err("load", &e));
        let render_fn = opt("render")?;
        if render_fn.is_none() && !info.zones.is_empty() {
            return Err(bad(
                plugin,
                "module declares zones but has no `render` function",
            ));
        }
        let apply_mode_fn = opt("apply_mode")?;
        let flush_fn = opt("flush")?;
        let (set_fan_fn, read_fans_fn, read_sensors_fn, shutdown_fn) = (
            opt("set_fan")?,
            opt("read_fans")?,
            opt("read_sensors")?,
            opt("shutdown")?,
        );
        let read_direct_fn = opt("read_direct")?;
        let tick_fn = opt("tick")?;
        let (display_fn, display_brightness_fn) = (opt("display")?, opt("set_display_brightness")?);
        let (
            display_background_fn,
            display_overlay_fn,
            start_h264_fn,
            push_h264_chunk_fn,
            query_h264_buffer_fn,
            stop_h264_fn,
        ) = (
            opt("display_background")?,
            opt("display_overlay")?,
            opt("start_h264")?,
            opt("push_h264_chunk")?,
            opt("query_h264_buffer")?,
            opt("stop_h264")?,
        );
        if display_fn.is_none() && !info.displays.is_empty() {
            return Err(bad(
                plugin,
                "module declares displays but has no `display` function",
            ));
        }
        if display_brightness_fn.is_none() && info.displays.iter().any(|d| d.has_brightness) {
            return Err(bad(
                plugin,
                "a display declares brightness but module has no `set_display_brightness`",
            ));
        }
        if info.displays.iter().any(|d| d.layers.is_some())
            && (display_background_fn.is_none() || display_overlay_fn.is_none())
        {
            return Err(bad(
                plugin,
                "a display declares layers but module lacks `display_background` or `display_overlay`",
            ));
        }
        if info
            .displays
            .iter()
            .any(|d| d.layers.as_ref().is_some_and(|l| l.h264))
            && (start_h264_fn.is_none()
                || push_h264_chunk_fn.is_none()
                || query_h264_buffer_fn.is_none()
                || stop_h264_fn.is_none())
        {
            return Err(bad(
                plugin,
                "a display declares h264 layers but module lacks H.264 streaming functions",
            ));
        }

        if let Some(init) = opt("init")? {
            vm.call::<_, ()>(
                "init",
                SLOW_BUDGET,
                &init,
                (&dev, &companions, &settings_table),
            )?;
        }

        let mut zone_buffers = HashMap::new();
        for z in &info.zones {
            let buf = vm
                .lua
                .create_buffer_with_capacity(z.led_count as usize * 3)
                .map_err(|e| vm.map_err("alloc frame buffer", &e))?;
            zone_buffers.insert(z.id.clone(), buf);
        }
        let frame_table = vm
            .lua
            .create_table()
            .map_err(|e| vm.map_err("alloc frame table", &e))?;

        Ok(Self {
            info,
            vm,
            dev,
            fast,
            render_fn,
            apply_mode_fn,
            flush_fn,
            set_fan_fn,
            read_fans_fn,
            read_sensors_fn,
            read_direct_fn,
            tick_fn,
            shutdown_fn,
            display_fn,
            display_brightness_fn,
            display_background_fn,
            display_overlay_fn,
            start_h264_fn,
            push_h264_chunk_fn,
            query_h264_buffer_fn,
            stop_h264_fn,
            display_budget,
            frame_table,
            zone_buffers,
            scratch: Vec::new(),
            display_dirty: false,
            last_display_at: None,
        })
    }

    fn note_display_alloc(&mut self) {
        self.display_dirty = true;
        self.last_display_at = Some(Instant::now());
    }

    fn collect_display_gc(&mut self) {
        if self.display_dirty {
            self.vm.gc_collect();
            self.display_dirty = false;
        }
    }

    fn lua_err(&self, what: &str, e: mlua::Error) -> Error {
        self.vm.map_err(what, &e)
    }

    /// Parse `{ id = number }` return tables, keeping only ids declared in the descriptor.
    fn number_map(
        &self,
        what: &str,
        value: Value,
        known: impl Fn(&str) -> bool,
    ) -> Result<HashMap<String, f64>> {
        let t = match value {
            Value::Nil => return Ok(HashMap::new()),
            Value::Table(t) => t,
            other => {
                return Err(bad(
                    &self.vm.plugin,
                    format!("{what} must return a table, got {}", other.type_name()),
                ))
            }
        };
        let mut out = HashMap::new();
        for pair in t.pairs::<String, f64>() {
            let (k, v) = pair.map_err(|e| self.lua_err(what, e))?;
            if known(&k) && v.is_finite() {
                out.insert(k, v);
            }
        }
        Ok(out)
    }
}

impl DeviceDriver for PluginDriver {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn render(&mut self, frame: &LightingFrame) -> Result<()> {
        let Some(render) = self.render_fn.clone() else {
            return Ok(());
        };
        for id in frame.zones.keys() {
            if !self.zone_buffers.contains_key(id) {
                return Err(Error::InvalidArgument(format!("unknown zone {id:?}")));
            }
        }
        for z in &self.info.zones {
            match frame.zones.get(&z.id) {
                Some(colors) => {
                    if colors.len() != z.led_count as usize {
                        return Err(Error::InvalidArgument(format!(
                            "zone {:?} expects {} colors, got {}",
                            z.id,
                            z.led_count,
                            colors.len()
                        )));
                    }
                    self.scratch.clear();
                    self.scratch
                        .extend(colors.iter().flat_map(|c| [c.r, c.g, c.b]));
                    let buf = &self.zone_buffers[&z.id];
                    buf.write_bytes(0, &self.scratch);
                    self.frame_table
                        .raw_set(z.id.as_str(), buf.clone())
                        .map_err(|e| self.lua_err("render", e))?;
                }
                None => self
                    .frame_table
                    .raw_set(z.id.as_str(), Value::Nil)
                    .map_err(|e| self.lua_err("render", e))?,
            }
        }
        self.vm
            .call::<_, ()>("render", self.fast, &render, (&self.dev, &self.frame_table))
    }

    fn apply_hardware_mode(&mut self, zone: &str, mode: &LightingMode) -> Result<bool> {
        if matches!(mode, LightingMode::Direct { .. }) {
            return Ok(false);
        }
        let zone_info = self
            .info
            .zones
            .iter()
            .find(|z| z.id == zone)
            .ok_or_else(|| Error::NotFound(format!("zone {zone:?}")))?;
        let hw_id = match mode {
            LightingMode::Effect { effect, .. } if effect.starts_with(HARDWARE_EFFECT_PREFIX) => {
                Some(effect.as_str())
            }
            _ => None,
        };
        if let Some(id) = hw_id {
            if !zone_info.hardware_effects.iter().any(|e| e.id == id) {
                return Err(Error::InvalidArgument(format!(
                    "zone {zone:?} has no hardware effect {id:?}"
                )));
            }
        }
        let Some(f) = self.apply_mode_fn.clone() else {
            return match hw_id {
                Some(id) => Err(Error::Unsupported(format!(
                    "plugin has no apply_mode, cannot run {id:?}"
                ))),
                None => Ok(false),
            };
        };
        let table = mode_to_lua(&self.vm.lua, mode).map_err(|e| self.lua_err("apply_mode", e))?;
        let accepted: Value =
            self.vm
                .call("apply_mode", SLOW_BUDGET, &f, (&self.dev, zone, table))?;
        let accepted = !matches!(accepted, Value::Nil | Value::Boolean(false));
        match (accepted, hw_id) {
            (false, Some(id)) => Err(Error::Unsupported(format!(
                "plugin declined hardware effect {id:?}"
            ))),
            (accepted, _) => Ok(accepted),
        }
    }

    fn flush_lighting(&mut self) -> Result<()> {
        let Some(f) = self.flush_fn.clone() else {
            return Ok(());
        };
        self.vm.call::<_, ()>("flush", SLOW_BUDGET, &f, &self.dev)
    }

    fn set_fan_percent(&mut self, channel: &str, percent: u8) -> Result<()> {
        let Some(f) = self.set_fan_fn.clone() else {
            return Err(Error::Unsupported("fan control".into()));
        };
        if !self.info.fans.iter().any(|c| c.id == channel) {
            return Err(Error::NotFound(format!("fan channel {channel:?}")));
        }
        self.vm.call::<_, ()>(
            "set_fan",
            self.fast,
            &f,
            (&self.dev, channel, percent.min(100)),
        )
    }

    fn read_fan_rpm(&mut self) -> Result<HashMap<String, u32>> {
        let Some(f) = self.read_fans_fn.clone() else {
            return Ok(HashMap::new());
        };
        let ret: Value = self.vm.call("read_fans", self.fast, &f, &self.dev)?;
        let fans = &self.info.fans;
        let map = self.number_map("read_fans", ret, |k| {
            fans.iter().any(|c| c.id == k && c.has_rpm)
        })?;
        Ok(map
            .into_iter()
            .map(|(k, v)| (k, v.max(0.0).round().min(f64::from(u32::MAX)) as u32))
            .collect())
    }

    fn read_sensors(&mut self) -> Result<HashMap<String, f32>> {
        let Some(f) = self.read_sensors_fn.clone() else {
            return Ok(HashMap::new());
        };
        let ret: Value = self.vm.call("read_sensors", self.fast, &f, &self.dev)?;
        let sensors = &self.info.sensors;
        let map = self.number_map("read_sensors", ret, |k| sensors.iter().any(|s| s.id == k))?;
        Ok(map.into_iter().map(|(k, v)| (k, v as f32)).collect())
    }

    fn tick(&mut self) -> Result<()> {
        if self.display_dirty
            && self
                .last_display_at
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.collect_display_gc();
        }
        let Some(f) = self.tick_fn.clone() else {
            return Ok(());
        };
        self.vm.call::<_, ()>("tick", self.fast, &f, &self.dev)
    }

    fn read_direct(&mut self, zone: &str) -> Result<Option<Vec<Rgb>>> {
        let Some(f) = self.read_direct_fn.clone() else {
            return Ok(None);
        };
        let leds = self
            .info
            .zones
            .iter()
            .find(|z| z.id == zone)
            .ok_or_else(|| Error::NotFound(format!("zone {zone:?}")))?
            .led_count as usize;
        let ret: Value = self
            .vm
            .call("read_direct", SLOW_BUDGET, &f, (&self.dev, zone))?;
        match ret {
            Value::Nil => Ok(None),
            Value::Buffer(b) => {
                let bytes = b.to_vec();
                if bytes.len() != leds * 3 {
                    return Err(bad(
                        &self.vm.plugin,
                        format!(
                            "read_direct returned {} bytes, zone {zone:?} has {leds} LEDs (3 bytes each)",
                            bytes.len()
                        ),
                    ));
                }
                let colors: Vec<Rgb> = bytes
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| Rgb {
                        r: c[0],
                        g: c[1],
                        b: c[2],
                    })
                    .collect();
                if let Ok(mut guard) = self.vm.direct_cache.write() {
                    guard.insert(zone.to_owned(), colors.clone());
                }
                Ok(Some(colors))
            }
            other => Err(bad(
                &self.vm.plugin,
                format!(
                    "read_direct must return a buffer or nil, got {}",
                    other.type_name()
                ),
            )),
        }
    }

    fn direct_cache(&self) -> Option<zerorgb_core::driver::DirectCache> {
        Some(std::sync::Arc::clone(&self.vm.direct_cache))
    }

    fn display_frame(&mut self, display: &str, image: &EncodedImage) -> Result<()> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        if (image.width, image.height, image.format) != (info.width, info.height, info.format) {
            return Err(Error::InvalidArgument(format!(
                "display {display:?} expects {}x{} {:?}, got {}x{} {:?}",
                info.width, info.height, info.format, image.width, image.height, image.format
            )));
        }
        let Some(f) = self.display_fn.clone() else {
            return Err(Error::Unsupported("displays".into()));
        };
        let buf = self
            .vm
            .lua
            .create_buffer(&image.data)
            .map_err(|e| self.lua_err("display", e))?;
        self.note_display_alloc();
        self.vm.call::<_, ()>(
            "display",
            self.display_budget,
            &f,
            (&self.dev, display, buf),
        )
    }

    fn display_background_frame(&mut self, display: &str, image: &EncodedImage) -> Result<()> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        if info.layers.is_none() {
            return Err(Error::Unsupported("display layers".into()));
        }
        if (image.width, image.height, image.format) != (info.width, info.height, info.format) {
            return Err(Error::InvalidArgument(format!(
                "display {display:?} expects {}x{} {:?}, got {}x{} {:?}",
                info.width, info.height, info.format, image.width, image.height, image.format
            )));
        }
        let Some(f) = self.display_background_fn.clone() else {
            return Err(Error::Unsupported("display layers".into()));
        };
        let buf = self
            .vm
            .lua
            .create_buffer(&image.data)
            .map_err(|e| self.lua_err("display_background", e))?;
        self.note_display_alloc();
        self.vm.call::<_, ()>(
            "display_background",
            self.display_budget,
            &f,
            (&self.dev, display, buf),
        )
    }

    fn take_io_timing(&mut self) -> Option<zerorgb_core::IoTiming> {
        crate::vm::take_io_timing(&self.dev)
    }

    fn display_overlay_png(&mut self, display: &str, png: &[u8]) -> Result<()> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        let Some(cap) = &info.layers else {
            return Err(Error::Unsupported("display layers".into()));
        };
        if cap
            .overlay_max_bytes
            .is_some_and(|max| png.len() > max as usize)
        {
            return Err(Error::InvalidArgument(format!(
                "overlay PNG is {} bytes, exceeds limit {}",
                png.len(),
                cap.overlay_max_bytes.unwrap_or(0)
            )));
        }
        let Some(f) = self.display_overlay_fn.clone() else {
            return Err(Error::Unsupported("display layers".into()));
        };
        let buf = self
            .vm
            .lua
            .create_buffer(png)
            .map_err(|e| self.lua_err("display_overlay", e))?;
        self.note_display_alloc();
        self.vm.call::<_, ()>(
            "display_overlay",
            self.display_budget,
            &f,
            (&self.dev, display, buf),
        )
    }

    fn start_display_h264(&mut self, display: &str, fps: u8) -> Result<()> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        if !info.layers.as_ref().is_some_and(|l| l.h264) {
            return Err(Error::Unsupported("display h264".into()));
        }
        let Some(f) = self.start_h264_fn.clone() else {
            return Err(Error::Unsupported("display h264".into()));
        };
        self.vm.call::<_, ()>(
            "start_h264",
            self.display_budget,
            &f,
            (&self.dev, display, fps),
        )
    }

    fn push_display_h264_chunk(
        &mut self,
        display: &str,
        chunk: &[u8],
        is_last: bool,
    ) -> Result<bool> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        let Some(cap) = info.layers.as_ref().filter(|l| l.h264) else {
            return Err(Error::Unsupported("display h264".into()));
        };
        if cap
            .h264_chunk_bytes
            .is_some_and(|max| chunk.len() > max as usize)
        {
            return Err(Error::InvalidArgument(format!(
                "h264 chunk is {} bytes, exceeds limit {}",
                chunk.len(),
                cap.h264_chunk_bytes.unwrap_or(0)
            )));
        }
        let Some(f) = self.push_h264_chunk_fn.clone() else {
            return Err(Error::Unsupported("display h264".into()));
        };
        let buf = self
            .vm
            .lua
            .create_buffer(chunk)
            .map_err(|e| self.lua_err("push_h264_chunk", e))?;
        self.note_display_alloc();
        let ret: Value = self.vm.call(
            "push_h264_chunk",
            self.display_budget,
            &f,
            (&self.dev, display, buf, is_last),
        )?;
        match ret {
            Value::Boolean(ready) => Ok(ready),
            other => Err(bad(
                &self.vm.plugin,
                format!(
                    "push_h264_chunk must return a boolean, got {}",
                    other.type_name()
                ),
            )),
        }
    }

    fn query_display_h264_buffer(&mut self, display: &str) -> Result<bool> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        if !info.layers.as_ref().is_some_and(|l| l.h264) {
            return Err(Error::Unsupported("display h264".into()));
        }
        let Some(f) = self.query_h264_buffer_fn.clone() else {
            return Err(Error::Unsupported("display h264".into()));
        };
        let ret: Value = self.vm.call(
            "query_h264_buffer",
            self.display_budget,
            &f,
            (&self.dev, display),
        )?;
        match ret {
            Value::Boolean(ready) => Ok(ready),
            other => Err(bad(
                &self.vm.plugin,
                format!(
                    "query_h264_buffer must return a boolean, got {}",
                    other.type_name()
                ),
            )),
        }
    }

    fn stop_display_h264(&mut self, display: &str) -> Result<()> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        let res = if info.layers.as_ref().is_some_and(|l| l.h264) {
            if let Some(f) = self.stop_h264_fn.clone() {
                self.vm
                    .call::<_, ()>("stop_h264", self.display_budget, &f, (&self.dev, display))
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        self.collect_display_gc();
        res
    }

    fn display_idle(&mut self, _display: &str) {
        self.collect_display_gc();
    }

    fn set_display_brightness(&mut self, display: &str, percent: u8) -> Result<()> {
        let info = self
            .info
            .displays
            .iter()
            .find(|d| d.id == display)
            .ok_or_else(|| Error::NotFound(format!("display {display:?}")))?;
        let (true, Some(f)) = (info.has_brightness, self.display_brightness_fn.clone()) else {
            return Err(Error::Unsupported("display brightness".into()));
        };
        self.vm.call::<_, ()>(
            "set_display_brightness",
            self.fast,
            &f,
            (&self.dev, display, percent.min(100)),
        )
    }

    fn shutdown(&mut self) {
        if let Some(f) = self.shutdown_fn.take() {
            if let Err(e) = self
                .vm
                .call::<_, ()>("shutdown", SLOW_BUDGET, &f, &self.dev)
            {
                tracing::warn!(plugin = %self.vm.plugin, "shutdown failed: {e}");
            }
        }
        self.collect_display_gc();
    }
}

/// Lua view of the persisted setting values: `{ key = true | integer | "text" }`.
fn settings_to_lua(lua: &Lua, settings: &DeviceSettings) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for (key, value) in settings {
        match value {
            SettingValue::Bool(b) => t.set(key.as_str(), *b)?,
            // Luau numbers are doubles; settings are small integers.
            SettingValue::Int(i) => t.set(key.as_str(), *i as f64)?,
            SettingValue::Text(s) => t.set(key.as_str(), s.as_str())?,
        }
    }
    Ok(t)
}

/// Lua view of a lighting mode for `apply_mode`: `{mode="off"}`, `{mode="static", color={r,g,b}}`
/// or `{mode="effect", effect=id, params={speed, brightness, reverse, colors={{r,g,b},...}}}`.
fn mode_to_lua(lua: &Lua, mode: &LightingMode) -> mlua::Result<Table> {
    let rgb = |c: &zerorgb_core::Rgb| -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.set("r", c.r)?;
        t.set("g", c.g)?;
        t.set("b", c.b)?;
        Ok(t)
    };
    let t = lua.create_table()?;
    match mode {
        LightingMode::Off => t.set("mode", "off")?,
        LightingMode::Static { color } => {
            t.set("mode", "static")?;
            t.set("color", rgb(color)?)?;
        }
        LightingMode::Effect { effect, params } => {
            t.set("mode", "effect")?;
            t.set("effect", effect.as_str())?;
            let p = lua.create_table()?;
            p.set("speed", params.speed)?;
            p.set("brightness", params.brightness)?;
            p.set("reverse", params.reverse)?;
            let colors = lua.create_table()?;
            for c in &params.colors {
                colors.push(rgb(c)?)?;
            }
            p.set("colors", colors)?;
            t.set("params", p)?;
        }
        LightingMode::Direct { .. } => t.set("mode", "direct")?,
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::chunk::Compiler;
    use zerorgb_core::transport::{HidDevice, HidDeviceInfo, TransportHandle};

    struct DummyHid(HidDeviceInfo);

    impl HidDevice for DummyHid {
        fn info(&self) -> &HidDeviceInfo {
            &self.0
        }
        fn write(&mut self, data: &[u8]) -> Result<usize> {
            Ok(data.len())
        }
        fn send_feature_report(&mut self, _data: &[u8]) -> Result<()> {
            Ok(())
        }
        fn get_feature_report(&mut self, _buf: &mut [u8]) -> Result<usize> {
            Ok(0)
        }
        fn read_timeout(&mut self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
            Ok(0)
        }
    }

    fn make_display_driver(script: &str) -> PluginDriver {
        let bytecode = Compiler::new().compile(script).unwrap();
        let modules = ModuleMap::default();
        let hid = HidDeviceInfo {
            path: "test:0".into(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page: 0xff00,
            usage: 1,
            interface_number: 0,
            serial_number: Some("SN".into()),
            manufacturer: None,
            product: Some("TestDisplay".into()),
        };
        let ep = OpenedEndpoint {
            role: PRIMARY_ROLE.into(),
            info: TransportInfo::Hid(hid.clone()),
            handle: TransportHandle::Hid(Box::new(DummyHid(hid))),
        };
        PluginDriver::create(
            "test.gc",
            "TestGC",
            PluginCode {
                entry: "main.luau",
                bytecode: &bytecode,
                modules: &modules,
                multiple_roles: &[],
                state_key: None,
            },
            None,
            vec![ep],
            &DeviceSettings::new(),
        )
        .unwrap()
    }

    #[test]
    fn display_idle_and_stop_h264_collect_dead_frame_buffers() {
        let script = r#"
local M = {}
function M.probe()
    return {
        name = "Test",
        displays = {
            {
                id = "lcd",
                width = 48,
                height = 48,
                format = "jpeg",
                layers = {
                    overlay_max_fps = 10,
                    h264 = true,
                    h264_chunk_bytes = 65536,
                },
            }
        }
    }
end
function M.display(dev, id, buf)
    local _tmp = buffer.create(32768)
end
function M.display_background(dev, id, buf) end
function M.display_overlay(dev, id, buf) end
function M.start_h264(dev, id, fps) end
function M.push_h264_chunk(dev, id, buf, is_last)
    local _tmp = buffer.create(32768)
    return true
end
function M.query_h264_buffer(dev, id) return true end
function M.stop_h264(dev, id) end
return M
"#;
        let mut drv = make_display_driver(script);
        drv.vm.gc_collect();
        let baseline = drv.vm.lua.used_memory();

        let img = EncodedImage {
            width: 48,
            height: 48,
            format: ImageFormat::Jpeg,
            data: vec![0xAA; 65_536],
        };
        for _ in 0..40 {
            drv.display_frame("lcd", &img).unwrap();
        }
        let peak = drv.vm.lua.used_memory();
        assert!(
            peak > baseline + 64 * 1024,
            "expected uncollected display garbage: peak={peak} baseline={baseline}"
        );

        drv.display_idle("lcd");
        let after_idle = drv.vm.lua.used_memory();
        assert!(
            after_idle <= baseline + 16 * 1024 && after_idle < peak,
            "expected display_idle GC to reclaim dead buffers: baseline={baseline} peak={peak} after_idle={after_idle}"
        );

        let chunk = vec![0x55; 65_536];
        for _ in 0..40 {
            drv.push_display_h264_chunk("lcd", &chunk, false).unwrap();
        }
        let h264_peak = drv.vm.lua.used_memory();
        assert!(
            h264_peak > after_idle + 64 * 1024,
            "expected uncollected h264 garbage: h264_peak={h264_peak} after_idle={after_idle}"
        );

        drv.stop_display_h264("lcd").unwrap();
        let after_stop = drv.vm.lua.used_memory();
        assert!(
            after_stop <= after_idle + 16 * 1024 && after_stop < h264_peak,
            "expected stop_display_h264 GC to reclaim dead buffers: after_idle={after_idle} h264_peak={h264_peak} after_stop={after_stop}"
        );
    }
}
