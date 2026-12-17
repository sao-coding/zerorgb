//! One effect script running on one zone.

use super::layout::Layout;
use super::EffectPlugin;
use crate::vm::{log_message, Budget, MEMORY_LIMIT};
use mlua::{
    AnyUserData, Function, Lua, LuaOptions, StdLib, Table, UserData, UserDataMethods, Value,
    VmState,
};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zerorgb_core::lighting::EffectParams;
use zerorgb_core::params::{ParamKind, ParamSpec, ParamValues};
use zerorgb_core::Rgb;
use zerorgb_engine::effects::{Effect, RenderContext};
use zerorgb_engine::signals::{
    ScreenGrid, SignalKind, Signals, SourceSettings, BINS, GRID_COLS, GRID_ROWS,
};

/// The scripts count frames, so they are ticked at this rate of effect time.
const TICK_HZ: f64 = 60.0;
/// Most ticks run for one rendered frame (a stalled renderer must not spiral).
const MAX_TICKS_PER_FRAME: i64 = 6;
/// Budget for one rendered frame, all ticks together.
const FRAME_BUDGET: Duration = Duration::from_millis(250);
const INIT_BUDGET: Duration = Duration::from_secs(2);
/// Longest rolling-average window of `audio.capture`.
const MAX_AVG: usize = 64;

/// The grid the script draws on, and which of its cells show on an LED.
#[derive(Default)]
struct Grid {
    colors: Vec<[u8; 3]>,
    active: Vec<bool>,
}

struct Buf(Arc<Mutex<Grid>>);

fn to_u8(v: f64) -> u8 {
    if v.is_finite() {
        v.round().clamp(0.0, 255.0) as u8
    } else {
        0
    }
}

pub(crate) fn hsv_to_rgb(h: f64, s: f64, v: f64) -> [u8; 3] {
    let h = if h.is_finite() {
        h.rem_euclid(360.0)
    } else {
        0.0
    };
    let s = if s.is_finite() {
        s.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        to_u8((r + m) * 255.0),
        to_u8((g + m) * 255.0),
        to_u8((b + m) * 255.0),
    ]
}

impl UserData for Buf {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("len", |_, this, ()| Ok(this.0.lock().colors.len()));
        // zerorgb extension: false for cells no LED reads (the gaps of a sparse matrix), so a
        // script may skip computing them.
        methods.add_method("is_active", |_, this, i: f64| {
            let g = this.0.lock();
            Ok(i >= 1.0 && g.active.get(i as usize - 1).copied().unwrap_or(false))
        });
        methods.add_method("set", |_, this, (i, r, g, b): (f64, f64, f64, f64)| {
            let mut buf = this.0.lock();
            if i >= 1.0 && i.is_finite() {
                if let Some(c) = buf.colors.get_mut(i as usize - 1) {
                    *c = [to_u8(r), to_u8(g), to_u8(b)];
                }
            }
            Ok(())
        });
        methods.add_method("set_hsv", |_, this, (i, h, s, v): (f64, f64, f64, f64)| {
            let mut buf = this.0.lock();
            if i >= 1.0 && i.is_finite() {
                if let Some(c) = buf.colors.get_mut(i as usize - 1) {
                    *c = hsv_to_rgb(h, s, v);
                }
            }
            Ok(())
        });
        methods.add_method("get", |_, this, i: f64| {
            let buf = this.0.lock();
            if i >= 1.0 && i.is_finite() {
                if let Some(c) = buf.colors.get(i as usize - 1) {
                    return Ok((c[0], c[1], c[2]));
                }
            }
            Ok((0, 0, 0))
        });
    }
}

/// A built `screen.capture` table: requested size, source grid, the table.
type ScreenCapture = (usize, usize, Box<ScreenGrid>, Table);

/// State the host callbacks (`audio.capture`, `screen.capture`) read.
#[derive(Default)]
struct Shared {
    signals: Mutex<Signals>,
    audio: Mutex<VecDeque<(Vec<f32>, f32)>>,
    /// Last `screen.capture` result: requested size, the grid it was built from, the table.
    /// Reused while the picture and the size stay the same.
    screen: Mutex<Option<ScreenCapture>>,
}

#[derive(PartialEq)]
struct LayoutKey {
    leds: usize,
    matrix: Option<(u32, u32)>,
    positions: Option<Vec<[f32; 2]>>,
}

pub struct EffectInstance {
    lua: Lua,
    budget: Arc<Budget>,
    name: String,
    on_tick: Function,
    on_shutdown: Option<Function>,
    shared: Arc<Shared>,
    buffer: Arc<Mutex<Grid>>,
    buffer_ud: AnyUserData,
    layout: Option<(LayoutKey, Layout)>,
    ticks_done: Option<i64>,
    signals: &'static [SignalKind],
    settings: Option<SourceSettings>,
    last_error: Option<String>,
}

/// Values handed to `on_params`: spec defaults overridden by valid user values.
pub fn resolve_values(specs: &[ParamSpec], user: &ParamValues) -> ParamValues {
    use serde_json::Value as J;
    let mut out = ParamValues::new();
    for s in specs {
        let v = user.get(&s.key);
        let num = |v: &J| v.as_f64().filter(|n| n.is_finite());
        let clamp = |n: f64| match (s.min, s.max) {
            (Some(lo), Some(hi)) if lo <= hi => n.clamp(lo, hi),
            _ => n,
        };
        let value = match s.kind {
            ParamKind::Slider => v
                .and_then(num)
                .map_or_else(|| s.default.clone(), |n| J::from(clamp(n))),
            ParamKind::Range => match v.and_then(J::as_array) {
                Some(a) if a.len() == 2 && a.iter().all(|x| num(x).is_some()) => J::Array(
                    a.iter()
                        .map(|x| J::from(clamp(num(x).unwrap_or(0.0))))
                        .collect(),
                ),
                _ => s.default.clone(),
            },
            ParamKind::Toggle => v
                .and_then(J::as_bool)
                .map_or_else(|| s.default.clone(), J::Bool),
            ParamKind::Select => match v {
                Some(x) if s.options.iter().any(|o| &o.value == x) => x.clone(),
                _ => s.default.clone(),
            },
            ParamKind::Color => match v.and_then(J::as_str) {
                Some(c) if is_hex_color(c) => J::String(c.to_owned()),
                _ => s.default.clone(),
            },
            ParamKind::Colors => match v.and_then(J::as_array) {
                Some(a) if a.iter().all(|c| c.as_str().is_some_and(is_hex_color)) => {
                    let max = s.max_count.map_or(usize::MAX, |m| m as usize);
                    let mut list: Vec<J> = a.iter().take(max).cloned().collect();
                    let min = s.min_count.map_or(0, |m| m as usize);
                    let default = s.default.as_array().cloned().unwrap_or_default();
                    while list.len() < min {
                        match default.get(list.len()) {
                            Some(c) => list.push(c.clone()),
                            None => break,
                        }
                    }
                    J::Array(list)
                }
                _ => s.default.clone(),
            },
            ParamKind::Display | ParamKind::Rect | ParamKind::AudioSource => {
                v.cloned().unwrap_or_else(|| s.default.clone())
            }
        };
        out.insert(s.key.clone(), value);
    }
    out
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn json_to_lua(lua: &Lua, v: &serde_json::Value) -> mlua::Result<Value> {
    use serde_json::Value as J;
    Ok(match v {
        J::Null => Value::Nil,
        J::Bool(b) => Value::Boolean(*b),
        J::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        J::String(s) => Value::String(lua.create_string(s)?),
        J::Array(a) => {
            let t = lua.create_table()?;
            for (i, x) in a.iter().enumerate() {
                t.raw_set(i + 1, json_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
        J::Object(m) => {
            let t = lua.create_table()?;
            for (k, x) in m {
                t.raw_set(k.as_str(), json_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
    })
}

fn source_settings(specs: &[ParamSpec], values: &ParamValues) -> Option<SourceSettings> {
    let mut any = false;
    let mut s = SourceSettings::default();
    for spec in specs {
        let v = values.get(&spec.key);
        match spec.kind {
            ParamKind::Display => {
                any = true;
                s.display = v.and_then(|v| v.as_str()).map(str::to_owned);
            }
            ParamKind::AudioSource => {
                any = true;
                s.audio_device = v.and_then(|v| v.as_str()).map(str::to_owned);
            }
            ParamKind::Rect => {
                any = true;
                if let Some(o) = v.and_then(|v| v.as_object()) {
                    // A named preset is resolved against the monitor when capturing.
                    let preset = o.get("preset").and_then(|p| p.as_str()).unwrap_or("custom");
                    if zerorgb_engine::signals::region_preset_rect(preset, 1920, 1080).is_some() {
                        s.region_preset = Some(preset.to_owned());
                        continue;
                    }
                    if preset == "full" {
                        continue;
                    }
                    let g = |k: &str| {
                        o.get(k)
                            .and_then(serde_json::Value::as_f64)
                            .map_or(0, |n| n.max(0.0) as u32)
                    };
                    let r = [g("x"), g("y"), g("w"), g("h")];
                    if r[2] > 0 && r[3] > 0 {
                        s.region = Some(r);
                    }
                }
            }
            _ => {}
        }
    }
    any.then_some(s)
}

impl EffectInstance {
    pub(super) fn new(plugin: &EffectPlugin, params: &EffectParams) -> Result<Self, String> {
        let name = format!("effect {}", plugin.id);
        let err = |what: &str, e: mlua::Error| format!("{name}: {what}: {e}");
        let libs = StdLib::COROUTINE
            | StdLib::TABLE
            | StdLib::STRING
            | StdLib::UTF8
            | StdLib::BIT
            | StdLib::MATH
            | StdLib::BUFFER
            | StdLib::VECTOR;
        let lua = Lua::new_with(libs, LuaOptions::default()).map_err(|e| err("new", e))?;
        // Inline small functions and unroll loops: the scripts are hot per-pixel code.
        lua.set_compiler(mlua::chunk::Compiler::new().set_optimization_level(2));
        lua.set_memory_limit(MEMORY_LIMIT)
            .map_err(|e| err("memory", e))?;
        let budget = Budget::new();
        let shared = Arc::new(Shared::default());
        let buffer = Arc::new(Mutex::new(Grid::default()));
        let started = Instant::now();

        install_globals(&lua, plugin, &shared, &name, started).map_err(|e| err("setup", e))?;
        let modules = plugin.modules.clone();
        let require = make_require(&lua, modules, &name).map_err(|e| err("setup", e))?;
        lua.globals()
            .raw_set("require", require)
            .map_err(|e| err("setup", e))?;
        lua.sandbox(true).map_err(|e| err("sandbox", e))?;
        {
            // The interrupt fires on every call and loop back-edge; reading the clock each time
            // would dominate cheap scripts, so the deadline is checked every 1024th time.
            let b = budget.clone();
            let counter = std::sync::atomic::AtomicU32::new(0);
            lua.set_interrupt(move |_| {
                let n = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n.is_multiple_of(1024) && b.exceeded() {
                    Err(b.error())
                } else {
                    Ok(VmState::Continue)
                }
            });
        }
        let buffer_ud = lua
            .create_userdata(Buf(buffer.clone()))
            .map_err(|e| err("buffer", e))?;

        budget.arm(INIT_BUDGET);
        let loaded = lua
            .load(plugin.entry.as_str())
            .set_name(format!("={}", plugin.entry_name))
            .eval::<Value>();
        let table = match loaded {
            Ok(Value::Table(t)) => t,
            Ok(other) => {
                budget.disarm();
                return Err(format!(
                    "{name}: {} must return the plugin table, got {}",
                    plugin.entry_name,
                    other.type_name()
                ));
            }
            Err(e) => {
                budget.disarm();
                return Err(err("load", e));
            }
        };
        let get = |k: &str| -> Option<Function> { table.get::<Option<Function>>(k).ok().flatten() };
        let on_tick = get("on_tick");
        let on_params = get("on_params");
        let on_init = get("on_init");
        let on_shutdown = get("on_shutdown");
        let specs = plugin.specs();
        let values = resolve_values(specs, &params.values);
        let res: mlua::Result<()> = (|| {
            if let Some(f) = on_init {
                f.call::<()>(())?;
            }
            if let Some(f) = on_params {
                let p = lua.create_table()?;
                for s in specs {
                    if matches!(
                        s.kind,
                        ParamKind::Display | ParamKind::Rect | ParamKind::AudioSource
                    ) {
                        continue;
                    }
                    if let Some(v) = values.get(&s.key) {
                        p.raw_set(s.key.as_str(), json_to_lua(&lua, v)?)?;
                    }
                }
                f.call::<()>(p)?;
            }
            Ok(())
        })();
        budget.disarm();
        res.map_err(|e| err("init", e))?;
        let on_tick = on_tick.ok_or_else(|| format!("{name}: plugin.on_tick is missing"))?;
        Ok(Self {
            lua,
            budget,
            name,
            on_tick,
            on_shutdown,
            shared,
            buffer,
            buffer_ud,
            layout: None,
            ticks_done: None,
            signals: plugin.signals,
            settings: source_settings(specs, &values),
            last_error: None,
        })
    }

    /// The last Lua error raised by `on_tick` (the effect keeps running on the next frame).
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    fn ensure_layout(&mut self, ctx: &RenderContext<'_>, leds: usize) {
        let key = LayoutKey {
            leds,
            matrix: ctx.matrix,
            positions: ctx.positions.map(<[[f32; 2]]>::to_vec),
        };
        if self.layout.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let layout = match (ctx.matrix, ctx.positions) {
            (Some((w, h)), _) => Layout::matrix(w as usize, h as usize, leds),
            (None, Some(p)) if p.len() == leds => Layout::from_positions(p),
            _ => Layout::linear(leds),
        };
        let cells = layout.cell_count();
        {
            let mut b = self.buffer.lock();
            b.colors.clear();
            b.colors.resize(cells, [0; 3]);
            b.active.clear();
            b.active.resize(cells, false);
            for c in &layout.cells {
                b.active[*c] = true;
            }
        }
        self.layout = Some((key, layout));
    }

    fn tick(&mut self, t: f64) -> mlua::Result<()> {
        let (w, h) = self
            .layout
            .as_ref()
            .map_or((1, 1), |(_, l)| (l.width, l.height));
        self.on_tick.call::<()>((t, self.buffer_ud.clone(), w, h))
    }
}

impl Effect for EffectInstance {
    fn render(&mut self, ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        self.ensure_layout(ctx, out.len());
        *self.shared.signals.lock() = *ctx.signals;
        if self.signals.contains(&SignalKind::AudioSpectrum) {
            let a = &ctx.signals.audio;
            let mut hist = self.shared.audio.lock();
            hist.push_back((a.bins.to_vec(), a.amplitude));
            while hist.len() > MAX_AVG {
                hist.pop_front();
            }
        }

        let target = (ctx.time.max(0.0) * TICK_HZ).floor() as i64;
        let done = self.ticks_done.unwrap_or(target - 1);
        let first = (done + 1).max(target - MAX_TICKS_PER_FRAME + 1);
        self.budget.arm(FRAME_BUDGET);
        let mut result = Ok(());
        for n in first..=target {
            result = self.tick(n as f64 / TICK_HZ);
            if result.is_err() {
                break;
            }
        }
        self.budget.disarm();
        self.ticks_done = Some(target.max(done));
        if let Err(e) = result {
            let msg = e.to_string();
            if self.last_error.as_deref() != Some(msg.as_str()) {
                tracing::warn!("{}: on_tick failed: {msg}", self.name);
                self.last_error = Some(msg);
            }
        }
        let Some((_, layout)) = &self.layout else {
            return;
        };
        let buf = self.buffer.lock();
        for (o, cell) in out.iter_mut().zip(&layout.cells) {
            let c = buf.colors.get(*cell).copied().unwrap_or([0; 3]);
            *o = Rgb {
                r: c[0],
                g: c[1],
                b: c[2],
            };
        }
    }

    fn signals(&self) -> &'static [SignalKind] {
        self.signals
    }

    fn source_settings(&self) -> Option<SourceSettings> {
        self.settings.clone()
    }
}

impl Drop for EffectInstance {
    fn drop(&mut self) {
        if let Some(f) = self.on_shutdown.take() {
            self.budget.arm(Duration::from_millis(500));
            let _ = f.call::<()>(());
            self.budget.disarm();
        }
        let _ = &self.lua;
    }
}

fn install_globals(
    lua: &Lua,
    plugin: &EffectPlugin,
    shared: &Arc<Shared>,
    name: &str,
    started: Instant,
) -> mlua::Result<()> {
    let globals = lua.globals();
    for n in [
        "require",
        "loadstring",
        "load",
        "dofile",
        "getfenv",
        "setfenv",
        "newproxy",
    ] {
        globals.raw_set(n, Value::Nil)?;
    }
    // Lua 5.1 / 5.3 helpers Luau dropped.
    lua.load(
        "unpack = unpack or table.unpack\n\
         if not math.pow then math.pow = function(a, b) return a ^ b end end\n\
         if not math.atan2 then math.atan2 = function(y, x)\n\
           if x > 0 then return math.atan(y / x)\n\
           elseif x < 0 then return math.atan(y / x) + (y >= 0 and math.pi or -math.pi)\n\
           elseif y > 0 then return math.pi / 2\n\
           elseif y < 0 then return -math.pi / 2 end\n\
           return 0 end end\n\
         if not math.mod then math.mod = math.fmod end",
    )
    .exec()?;
    let log = {
        let p: Arc<str> = name.into();
        lua.create_function(move |_, msg: mlua::LuaString| {
            log_message(&p, &msg.to_string_lossy());
            Ok(())
        })?
    };
    globals.raw_set("print", log.clone())?;

    let host = lua.create_table()?;
    host.raw_set(
        "hsv_to_rgb",
        lua.create_function(|_, (h, s, v): (f64, f64, f64)| {
            let c = hsv_to_rgb(h, s, v);
            Ok((c[0], c[1], c[2]))
        })?,
    )?;
    host.raw_set("log", log)?;
    globals.raw_set("host", host)?;

    let os = lua.create_table()?;
    os.raw_set(
        "time",
        lua.create_function(|_, _t: Value| {
            Ok(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs() as f64))
        })?,
    )?;
    os.raw_set(
        "clock",
        lua.create_function(move |_, ()| Ok(started.elapsed().as_secs_f64()))?,
    )?;
    os.raw_set("date", lua.create_function(os_date)?)?;
    globals.raw_set("os", os)?;

    if plugin.has_permission("audio:capture") {
        let audio = lua.create_table()?;
        let sh = shared.clone();
        audio.raw_set(
            "capture",
            lua.create_function(move |lua, avg: Option<f64>| {
                let n = avg
                    .filter(|a| a.is_finite())
                    .map_or(1, |a| a.round().max(1.0) as usize);
                let hist = sh.audio.lock();
                let take = n.min(hist.len()).max(1);
                let mut bins = vec![0.0f64; BINS];
                let mut amp = 0.0f64;
                for (b, a) in hist.iter().rev().take(take) {
                    for (acc, v) in bins.iter_mut().zip(b) {
                        *acc += f64::from(*v);
                    }
                    amp += f64::from(*a);
                }
                let div = take as f64;
                let t = lua.create_sequence_from(bins.iter().map(|v| v / div))?;
                let out = lua.create_table()?;
                out.raw_set("bins", t)?;
                out.raw_set("amplitude", amp / div)?;
                Ok(out)
            })?,
        )?;
        globals.raw_set("audio", audio)?;
    }
    if plugin.has_permission("screen:capture") {
        let screen = lua.create_table()?;
        let sh = shared.clone();
        screen.raw_set(
            "capture",
            lua.create_function(move |lua, (w, h): (f64, f64)| {
                let w = (w.max(1.0) as usize).min(256);
                let h = (h.max(1.0) as usize).min(256);
                let grid = sh.signals.lock().screen;
                if let Some((cw, ch, g, t)) = &*sh.screen.lock() {
                    if *cw == w && *ch == h && **g == grid {
                        return Ok(Some(t.clone()));
                    }
                }
                let packed = (0..h).flat_map(|y| {
                    let gy = (y * GRID_ROWS / h).min(GRID_ROWS - 1);
                    let grid = &grid;
                    (0..w).map(move |x| {
                        let gx = (x * GRID_COLS / w).min(GRID_COLS - 1);
                        let c = grid.cells[gy * GRID_COLS + gx];
                        f64::from(u32::from(c[0]) * 65536 + u32::from(c[1]) * 256 + u32::from(c[2]))
                    })
                });
                let pixels = lua.create_sequence_from(packed)?;
                let out = lua.create_table()?;
                out.raw_set("width", w)?;
                out.raw_set("height", h)?;
                out.raw_set("pixels", pixels)?;
                *sh.screen.lock() = Some((w, h, Box::new(grid), out.clone()));
                Ok(Some(out))
            })?,
        )?;
        globals.raw_set("screen", screen)?;
    }
    if plugin.has_permission("media:album_art") {
        let media = lua.create_table()?;
        media.raw_set(
            "album_art",
            lua.create_function(|_, _: mlua::MultiValue| Ok(Value::Nil))?,
        )?;
        globals.raw_set("media", media)?;
    }
    Ok(())
}

/// `os.date(format, time)`: `"*t"` gives a table, anything else an strftime string (local time).
fn os_date(lua: &Lua, (fmt, t): (Option<String>, Option<f64>)) -> mlua::Result<Value> {
    use chrono::{Datelike, Local, TimeZone, Timelike, Utc};
    let fmt = fmt.unwrap_or_else(|| "%c".into());
    let (utc, fmt) = match fmt.strip_prefix('!') {
        Some(rest) => (true, rest.to_owned()),
        None => (false, fmt),
    };
    let secs = t.map_or_else(|| Utc::now().timestamp(), |t| t as i64);
    let Some(utc_time) = Utc.timestamp_opt(secs, 0).single() else {
        return Ok(Value::Nil);
    };
    let local = utc_time.with_timezone(&Local);
    macro_rules! fields {
        ($d:expr) => {{
            let d = $d;
            if fmt == "*t" {
                let tb = lua.create_table()?;
                tb.raw_set("year", d.year())?;
                tb.raw_set("month", d.month())?;
                tb.raw_set("day", d.day())?;
                tb.raw_set("hour", d.hour())?;
                tb.raw_set("min", d.minute())?;
                tb.raw_set("sec", d.second())?;
                tb.raw_set("wday", d.weekday().number_from_sunday())?;
                tb.raw_set("yday", d.ordinal())?;
                tb.raw_set("isdst", false)?;
                Value::Table(tb)
            } else {
                let mut s = String::new();
                let _ = write!(s, "{}", d.format(&fmt));
                Value::String(lua.create_string(&s)?)
            }
        }};
    }
    Ok(if utc {
        fields!(utc_time)
    } else {
        fields!(local)
    })
}

/// `require(name)`: the plugin's own `.lua` files, with `.` or `/` as separator.
fn make_require(
    lua: &Lua,
    modules: Arc<HashMap<String, String>>,
    plugin: &str,
) -> mlua::Result<Function> {
    const KEY: &str = "zerorgb.effect_modules";
    lua.set_named_registry_value(KEY, lua.create_table()?)?;
    let plugin = plugin.to_owned();
    lua.create_function(move |lua, name: String| {
        let norm = name
            .trim_end_matches(".lua")
            .replace('.', "/")
            .trim_start_matches("./")
            .to_owned();
        let Some(src) = modules.get(&norm) else {
            return Err(mlua::Error::runtime(format!(
                "{plugin}: require: unknown module {name:?}"
            )));
        };
        let loaded: Table = lua.named_registry_value(KEY)?;
        let cached: Value = loaded.raw_get(norm.as_str())?;
        if !cached.is_nil() {
            return Ok(cached);
        }
        // Guard against cycles: a placeholder marks a module as loading.
        loaded.raw_set(norm.as_str(), false)?;
        let v = lua
            .load(src.as_str())
            .set_name(format!("={norm}.lua"))
            .eval::<Value>();
        let v = match v {
            Ok(Value::Nil) => Value::Boolean(true),
            Ok(v) => v,
            Err(e) => {
                loaded.raw_set(norm.as_str(), Value::Nil)?;
                return Err(e);
            }
        };
        loaded.raw_set(norm.as_str(), v.clone())?;
        Ok(v)
    })
}
