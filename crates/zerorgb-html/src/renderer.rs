//! HTML/CSS rendering via MiniJinja + Takumi, with `undeclared_variables` caching and `@keyframes` cycle caching.

use crate::context::TemplateContext;
#[cfg(feature = "engine")]
use crate::context::{register_helpers, ScreenCtx};
use crate::error::Result;
#[cfg(feature = "engine")]
use crate::error::{Diagnostic, DiagnosticKind, HtmlError};
#[cfg(feature = "engine")]
use crate::fonts::{load_widget_fonts, system_fonts};
#[cfg(feature = "engine")]
use crate::widget::{resolve_asset_path, validate_asset_url, WidgetPackage};
#[cfg(feature = "engine")]
use image::codecs::gif::GifDecoder;
#[cfg(feature = "engine")]
use image::AnimationDecoder;
use image::RgbaImage;
#[cfg(feature = "engine")]
use minijinja::{Environment, UndefinedBehavior};
use serde::{Deserialize, Serialize};
#[cfg(feature = "engine")]
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
#[cfg(feature = "engine")]
use std::io::Cursor;
#[cfg(feature = "engine")]
use std::sync::Arc;
use std::time::Duration;
#[cfg(feature = "engine")]
use std::time::Instant;
#[cfg(feature = "engine")]
use takumi::parse_html;
#[cfg(feature = "engine")]
use takumi::prelude::{Fonts, FromHtmlOptions, ImageSource, RenderOptions, StyleSheet, Viewport};
#[cfg(feature = "engine")]
use takumi::{needs, render};
#[cfg(feature = "engine")]
use zerorgb_core::display::{DisplayInfo, EncodedImage};

/// MiniJinja instruction budget per frame.
pub const TEMPLATE_FUEL_LIMIT: u64 = 100_000;
/// Maximum rendered HTML output size (512 KB).
pub const MAX_HTML_OUTPUT_BYTES: usize = 512 * 1024;
/// Maximum per-frame render time before logging/treating as timeout (200 ms).
pub const RENDER_TIMEOUT: Duration = Duration::from_millis(200);
/// Maximum periodic `@keyframes` cycle length eligible for full-cycle caching (10 s).
pub const MAX_PERIODIC_CYCLE_MS: u64 = 10_000;
/// Hard cap on HTML widget animation FPS.
pub const MAX_HTML_FPS: u32 = 30;
/// Maximum number of cached periodic cycles (keyed by data cache key).
#[cfg(feature = "engine")]
const CYCLE_CACHE_CAP: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationPlan {
    /// No `@keyframes` and no animated images: re-render only when data cache key changes.
    Static,
    /// Periodic `@keyframes` (or animated image) with known cycle <= 10 s: cache one cycle per data key.
    Periodic { cycle_ms: u64 },
    /// Non-periodic or long (> 10 s) animation: render at `t_ms` at target FPS.
    Continuous,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsedVars {
    pub uses_minute: bool,
    pub uses_second: bool,
    pub uses_all_sensors: bool,
    pub sensor_keys: Vec<String>,
    pub uses_cpu: bool,
    pub uses_gpu: bool,
    pub uses_ram: bool,
    pub uses_fans: bool,
    pub uses_net: bool,
}

impl UsedVars {
    pub fn from_template(vars: &HashSet<String>, html_source: &str) -> Self {
        let mut uses_minute = false;
        let mut uses_second = false;
        let mut uses_all_sensors = false;
        let mut sensor_keys = Vec::new();
        let mut uses_cpu = false;
        let mut uses_gpu = false;
        let mut uses_ram = false;
        let mut uses_fans = false;
        let mut uses_net = false;

        for v in vars {
            if v == "now" || v.starts_with("now.") {
                uses_minute = true;
                if v == "now.second" || (v == "now" && html_source.contains("%S")) {
                    uses_second = true;
                }
            } else if v == "sensors" {
                uses_all_sensors = true;
            } else if let Some(rest) = v.strip_prefix("sensors.") {
                // e.g. `sensors.gpu0:temp.value` -> take first component or full key
                let key = rest.split('.').take(2).collect::<Vec<_>>().join(".");
                if !key.is_empty() {
                    sensor_keys.push(key);
                }
                uses_all_sensors = true;
            } else if v == "cpu" || v.starts_with("cpu.") {
                uses_cpu = true;
            } else if v == "gpu" || v.starts_with("gpu.") {
                uses_gpu = true;
            } else if v == "ram" || v.starts_with("ram.") {
                uses_ram = true;
            } else if v == "fans" || v.starts_with("fans.") {
                uses_fans = true;
            } else if v == "net" || v.starts_with("net.") {
                uses_net = true;
            }
        }

        // Also check `strftime` with `%S` anywhere in template
        if html_source.contains("strftime") && html_source.contains("%S") {
            uses_second = true;
            uses_minute = true;
        }

        Self {
            uses_minute,
            uses_second,
            uses_all_sensors,
            sensor_keys,
            uses_cpu,
            uses_gpu,
            uses_ram,
            uses_fans,
            uses_net,
        }
    }
}

/// Computes the data cache key for `ctx` restricted to fields in `used`.
pub fn compute_data_key(ctx: &TemplateContext, used: &UsedVars) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ctx.screen.width.hash(&mut h);
    ctx.screen.height.hash(&mut h);
    ctx.screen.round.hash(&mut h);

    if used.uses_minute {
        ctx.now.year.hash(&mut h);
        ctx.now.month.hash(&mut h);
        ctx.now.day.hash(&mut h);
        ctx.now.hour.hash(&mut h);
        ctx.now.minute.hash(&mut h);
    }
    if used.uses_second {
        ctx.now.second.hash(&mut h);
    }

    let hash_sensor = |h: &mut std::collections::hash_map::DefaultHasher,
                       name: &str,
                       s: &Option<crate::context::SensorCtx>| {
        name.hash(h);
        if let Some(s) = s {
            1u8.hash(h);
            // Quantize to 0.1 display resolution
            let q = (s.value * 10.0).round() as i64;
            q.hash(h);
            s.unit.hash(h);
        } else {
            0u8.hash(h);
        }
    };

    if used.uses_all_sensors {
        for (k, s) in &ctx.sensors {
            k.hash(&mut h);
            let q = (s.value * 10.0).round() as i64;
            q.hash(&mut h);
        }
    } else {
        for k in &used.sensor_keys {
            hash_sensor(&mut h, k, &ctx.sensors.get(k).cloned());
        }
    }

    if used.uses_cpu {
        hash_sensor(&mut h, "cpu.temp", &ctx.cpu.temp);
        hash_sensor(&mut h, "cpu.load", &ctx.cpu.load);
        hash_sensor(&mut h, "cpu.clock", &ctx.cpu.clock);
        hash_sensor(&mut h, "cpu.power", &ctx.cpu.power);
    }
    if used.uses_gpu {
        hash_sensor(&mut h, "gpu.temp", &ctx.gpu.temp);
        hash_sensor(&mut h, "gpu.load", &ctx.gpu.load);
        hash_sensor(&mut h, "gpu.clock", &ctx.gpu.clock);
        hash_sensor(&mut h, "gpu.power", &ctx.gpu.power);
        hash_sensor(&mut h, "gpu.vram", &ctx.gpu.vram);
    }
    if used.uses_ram {
        hash_sensor(&mut h, "ram.load", &ctx.ram.load);
        hash_sensor(&mut h, "ram.used", &ctx.ram.used);
        hash_sensor(&mut h, "ram.total", &ctx.ram.total);
    }
    if used.uses_fans {
        ctx.fans.len().hash(&mut h);
        for f in &ctx.fans {
            f.label.hash(&mut h);
            (f.rpm.round() as i64).hash(&mut h);
        }
    }
    if used.uses_net {
        hash_sensor(&mut h, "net.up", &ctx.net.up);
        hash_sensor(&mut h, "net.down", &ctx.net.down);
    }

    for (k, v) in &ctx.params {
        k.hash(&mut h);
        v.to_string().hash(&mut h);
    }

    h.finish()
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn strip_template_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while !rest.is_empty() {
        let next_jinja = rest.find("{#");
        let next_html = rest.find("<!--");
        let (idx, open_len, close_pat) = match (next_jinja, next_html) {
            (Some(a), Some(b)) if a <= b => (a, 2, "#}"),
            (Some(_), Some(b)) => (b, 4, "-->"),
            (Some(a), None) => (a, 2, "#}"),
            (None, Some(b)) => (b, 4, "-->"),
            (None, None) => {
                out.push_str(rest);
                break;
            }
        };
        out.push_str(&rest[..idx]);
        let after_open = &rest[idx + open_len..];
        if let Some(close) = after_open.find(close_pat) {
            rest = &after_open[close + close_pat.len()..];
        } else {
            break;
        }
    }
    out
}

fn contains_ident(haystack: &str, ident: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(ident) {
        let start = pos + rel;
        let end = start + ident.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = start + 1;
    }
    false
}

fn contains_member_access(haystack: &str, obj: &str, field: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(obj) {
        let start = pos + rel;
        let end = start + obj.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        if left_ok {
            let after = haystack[end..].trim_start();
            if let Some(rest) = after.strip_prefix('.') {
                let r = rest.trim_start();
                if let Some(tail) = r.strip_prefix(field) {
                    if tail.as_bytes().first().is_none_or(|&b| !is_ident_byte(b)) {
                        return true;
                    }
                }
            } else if let Some(rest) = after.strip_prefix('[') {
                let r = rest.trim_start();
                let inner = r
                    .strip_prefix('"')
                    .and_then(|s| s.strip_prefix(field))
                    .and_then(|s| s.strip_prefix('"'))
                    .or_else(|| {
                        r.strip_prefix('\'')
                            .and_then(|s| s.strip_prefix(field))
                            .and_then(|s| s.strip_prefix('\''))
                    });
                if let Some(tail) = inner {
                    if tail.trim_start().starts_with(']') {
                        return true;
                    }
                }
            }
        }
        pos = start + 1;
    }
    false
}

fn looks_like_sensor_key(s: &str) -> bool {
    if s.is_empty() || s.starts_with('#') || s.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((ns, field)) = s.split_once(':') else {
        return false;
    };
    !ns.is_empty()
        && !field.is_empty()
        && !ns.eq_ignore_ascii_case("http")
        && !ns.eq_ignore_ascii_case("https")
        && !ns.eq_ignore_ascii_case("data")
        && !ns.eq_ignore_ascii_case("file")
}

/// Returns sensor hub keys referenced by an HTML widget package and its layer parameters.
///
/// Inspects merged parameter values (for `sensors[params.*]` patterns) and direct template
/// expressions (`gpu.power`, `sensors["gpu0:power"]`, `sensors.gpu0:power`, etc.) without
/// starting the out-of-process HTML renderer.
pub fn widget_referenced_sensors(
    pkg: &crate::widget::WidgetPackage,
    layer_params: &serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    let mut keys = HashSet::new();
    let merged = pkg.manifest.merged_params(layer_params);

    for p in &pkg.manifest.params {
        if p.kind == crate::widget::ParamType::Sensor {
            if let Some(s) = merged.get(&p.key).and_then(serde_json::Value::as_str) {
                if !s.trim().is_empty() {
                    keys.insert(s.trim().to_owned());
                }
            }
        }
    }
    for v in merged.values() {
        if let Some(s) = v.as_str() {
            let t = s.trim();
            if looks_like_sensor_key(t) {
                keys.insert(t.to_owned());
            }
        }
    }

    let stripped = strip_template_comments(&pkg.html);
    const SHORTHANDS: &[(&str, &str, &str)] = &[
        ("gpu", "temp", "gpu0:temp"),
        ("gpu", "load", "gpu0:load"),
        ("gpu", "clock", "gpu0:clock"),
        ("gpu", "power", "gpu0:power"),
        ("gpu", "vram", "gpu0:vram"),
        ("cpu", "temp", "system:cpu.temp"),
        ("cpu", "load", "system:cpu.load"),
        ("cpu", "clock", "system:cpu.clock"),
        ("cpu", "power", "system:cpu.power"),
        ("ram", "load", "system:ram.load"),
        ("ram", "used", "system:ram.used_mb"),
        ("ram", "total", "system:ram.total_mb"),
        ("net", "up", "system:net.up"),
        ("net", "down", "system:net.down"),
    ];
    for &(obj, field, sensor_key) in SHORTHANDS {
        if contains_member_access(&stripped, obj, field) {
            keys.insert(sensor_key.to_owned());
        }
    }

    // Handle bare `gpu` alias in template blocks (e.g. `{% set g = gpu %}{{ g.power.value }}`).
    let mut rest = stripped.as_str();
    let mut exprs = String::new();
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        if let Some(close) = after.find("}}") {
            exprs.push_str(&after[..close]);
            exprs.push(' ');
            rest = &after[close + 2..];
        } else {
            break;
        }
    }
    let mut rest = stripped.as_str();
    while let Some(open) = rest.find("{%") {
        let after = &rest[open + 2..];
        if let Some(close) = after.find("%}") {
            exprs.push_str(&after[..close]);
            exprs.push(' ');
            rest = &after[close + 2..];
        } else {
            break;
        }
    }
    if contains_ident(&exprs, "gpu") && exprs.contains(".power") {
        keys.insert("gpu0:power".to_owned());
    }

    // Scan for explicit `gpu<N>:<field>` literals (e.g. `sensors["gpu1:power"]`).
    let bytes = stripped.as_bytes();
    let mut pos = 0;
    while let Some(rel) = stripped[pos..].find("gpu") {
        let start = pos + rel;
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        if left_ok {
            let tail = &stripped[start + 3..];
            let digits_len = tail.bytes().take_while(u8::is_ascii_digit).count();
            if digits_len > 0 && tail.as_bytes().get(digits_len) == Some(&b':') {
                let field_start = digits_len + 1;
                let field_len = tail[field_start..]
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.')
                    .count();
                if field_len > 0 {
                    keys.insert(stripped[start..start + 3 + field_start + field_len].to_owned());
                }
            }
        }
        pos = start + 3;
    }

    let mut out: Vec<String> = keys.into_iter().collect();
    out.sort();
    out
}

/// Parses a CSS time value like `"2s"`, `"500ms"`, `"1.5s"` into milliseconds.
fn parse_css_duration_ms(token: &str) -> Option<u64> {
    let t = token.trim().trim_end_matches([',', ';']);
    if let Some(ms) = t.strip_suffix("ms") {
        let v: f64 = ms.parse().ok()?;
        if v > 0.0 && v.is_finite() {
            return Some(v.round() as u64);
        }
    } else if let Some(s) = t.strip_suffix('s') {
        let v: f64 = s.parse().ok()?;
        if v > 0.0 && v.is_finite() {
            return Some((v * 1000.0).round() as u64);
        }
    }
    None
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

fn lcm(a: u64, b: u64) -> Option<u64> {
    if a == 0 || b == 0 {
        return None;
    }
    (a / gcd(a, b)).checked_mul(b)
}

/// Analyzes CSS `@keyframes` and `animation` declarations to determine the animation plan.
pub fn analyze_css_animations(css_sources: &[&str]) -> AnimationPlan {
    let combined = css_sources.join("\n");
    if !combined.contains("@keyframes") {
        return AnimationPlan::Static;
    }
    let mut durations_ms: Vec<u64> = Vec::new();
    let mut has_animation_decl = false;

    for line in combined.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("animation:") || lower.contains("animation-duration:") {
            has_animation_decl = true;
            if let Some((_, rhs)) = lower.split_once(':') {
                for tok in rhs.split_whitespace() {
                    if let Some(ms) = parse_css_duration_ms(tok) {
                        durations_ms.push(ms);
                    }
                }
            }
        }
    }

    if !has_animation_decl {
        return AnimationPlan::Static;
    }
    if durations_ms.is_empty() {
        return AnimationPlan::Continuous;
    }

    let mut cycle = durations_ms[0];
    for &d in &durations_ms[1..] {
        let Some(next) = lcm(cycle, d) else {
            return AnimationPlan::Continuous;
        };
        cycle = next;
        if cycle > MAX_PERIODIC_CYCLE_MS {
            return AnimationPlan::Continuous;
        }
    }
    if cycle <= MAX_PERIODIC_CYCLE_MS {
        AnimationPlan::Periodic { cycle_ms: cycle }
    } else {
        AnimationPlan::Continuous
    }
}

#[cfg(feature = "engine")]
struct CycleEntry {
    data_key: u64,
    frames: Vec<Option<Arc<EncodedImage>>>,
}

/// Compiled HTML widget renderer for a target screen/layer size.
#[cfg(feature = "engine")]
pub struct HtmlRenderer {
    widget: WidgetPackage,
    screen: ScreenCtx,
    env: Environment<'static>,
    used_vars: UsedVars,
    fonts: Fonts,
    loaded_font_urls: HashSet<String>,
    image_cache: HashMap<Arc<str>, ImageSource>,
    animation_plan: AnimationPlan,
    effective_fps: u32,
    measured_render_ms: Option<f64>,
    logged_cost: bool,
    last_static: Option<(u64, Arc<EncodedImage>)>,
    cycle_cache: Vec<CycleEntry>,
    last_good_frame: Option<Arc<EncodedImage>>,
    diagnostics: Vec<Diagnostic>,
}

#[cfg(feature = "engine")]
impl HtmlRenderer {
    pub fn new(widget: WidgetPackage, screen: ScreenCtx, device_max_fps: u32) -> Result<Self> {
        let mut env = Environment::new();
        env.set_fuel(Some(TEMPLATE_FUEL_LIMIT));
        env.set_undefined_behavior(UndefinedBehavior::Chainable);
        register_helpers(&mut env);

        if let Some(dir) = widget.dir.clone() {
            env.set_loader(move |name| {
                let path = resolve_asset_path(&dir, name).map_err(|e| {
                    minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e.to_string())
                })?;
                match std::fs::read_to_string(&path) {
                    Ok(s) => Ok(Some(s)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(e) => Err(minijinja::Error::new(
                        minijinja::ErrorKind::InvalidOperation,
                        e.to_string(),
                    )),
                }
            });
        }

        env.add_template_owned("widget.html".to_owned(), widget.html.clone())
            .map_err(|e| HtmlError::Template {
                message: e.to_string(),
                line: e.line(),
            })?;

        let tmpl = env
            .get_template("widget.html")
            .map_err(|e| HtmlError::Template {
                message: e.to_string(),
                line: e.line(),
            })?;
        let vars = tmpl.undeclared_variables(true);
        let used_vars = UsedVars::from_template(&vars, &widget.html);

        let animation_plan = analyze_css_animations(&[&widget.css, &widget.html]);
        let effective_fps = widget
            .manifest
            .fps
            .unwrap_or(device_max_fps)
            .clamp(1, MAX_HTML_FPS);

        Ok(Self {
            widget,
            screen,
            env,
            used_vars,
            fonts: system_fonts(),
            loaded_font_urls: HashSet::new(),
            image_cache: HashMap::new(),
            animation_plan,
            effective_fps,
            measured_render_ms: None,
            logged_cost: false,
            last_static: None,
            cycle_cache: Vec::new(),
            last_good_frame: None,
            diagnostics: Vec::new(),
        })
    }

    pub fn widget_id(&self) -> &str {
        &self.widget.manifest.id
    }

    pub fn used_vars(&self) -> &UsedVars {
        &self.used_vars
    }

    pub fn set_viewport(&mut self, width: u32, height: u32) {
        self.screen.width = width.max(1);
        self.screen.height = height.max(1);
    }

    pub fn animation_plan(&self) -> AnimationPlan {
        self.animation_plan
    }

    pub fn effective_fps(&self) -> u32 {
        self.effective_fps
    }

    pub fn measured_render_ms(&self) -> Option<f64> {
        self.measured_render_ms
    }

    pub fn uses_minute(&self) -> bool {
        self.used_vars.uses_minute
    }

    pub fn uses_second(&self) -> bool {
        self.used_vars.uses_second
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn data_key(&self, ctx: &TemplateContext) -> u64 {
        compute_data_key(ctx, &self.used_vars)
    }

    /// Evaluates the MiniJinja template and renders an upright `RgbaImage` at `time_ms`.
    pub fn render_rgba(&mut self, ctx: &TemplateContext, time_ms: u64) -> Result<RgbaImage> {
        self.diagnostics.clear();
        let started = Instant::now();

        let tmpl = self
            .env
            .get_template("widget.html")
            .map_err(|e| HtmlError::Template {
                message: e.to_string(),
                line: e.line(),
            })?;

        let rendered_html =
            tmpl.render(minijinja::value::Serde(ctx))
                .map_err(|e| HtmlError::Template {
                    message: e.to_string(),
                    line: e.line(),
                })?;

        if rendered_html.len() > MAX_HTML_OUTPUT_BYTES {
            return Err(HtmlError::OutputTooLarge {
                max: MAX_HTML_OUTPUT_BYTES,
            });
        }

        let parsed = parse_html(&rendered_html, FromHtmlOptions::default())
            .map_err(|e| HtmlError::Render(format!("html parse: {e}")))?;

        let mut css_sheets = Vec::new();
        if !self.widget.css.trim().is_empty() {
            css_sheets.push(self.widget.css.as_str());
        }
        for s in &parsed.css {
            css_sheets.push(s.as_str());
        }

        let stylesheet = StyleSheet::parse_list_loosy(&css_sheets);
        for ignored in stylesheet.ignored_declarations() {
            self.diagnostics.push(Diagnostic {
                kind: DiagnosticKind::Css,
                message: format!("ignored CSS: {ignored:?}"),
                line: None,
                file: Some("style.css".into()),
            });
        }

        // Update animation plan if template dynamically injected <style> with @keyframes
        if !parsed.css.is_empty() {
            let plan = analyze_css_animations(&css_sheets);
            if plan != self.animation_plan {
                self.animation_plan = plan;
                self.cycle_cache.clear();
            }
        }

        let stylesheet = Arc::new(stylesheet);
        let viewport = Viewport::new((self.screen.width.max(1), self.screen.height.max(1)));

        // Inspect needed fonts and images
        let probe_opts = RenderOptions::builder()
            .viewport(viewport)
            .node(parsed.node.clone())
            .fonts(&self.fonts)
            .stylesheet(Arc::clone(&stylesheet))
            .build();
        let render_needs = needs(probe_opts);

        if !render_needs.font_files.is_empty() {
            let font_errs = load_widget_fonts(
                &mut self.fonts,
                self.widget.dir.as_deref(),
                render_needs.font_files,
                &mut self.loaded_font_urls,
            );
            for msg in font_errs {
                self.diagnostics.push(Diagnostic {
                    kind: DiagnosticKind::Asset,
                    message: msg,
                    line: None,
                    file: None,
                });
            }
        }

        let mut images: HashMap<Arc<str>, ImageSource> = HashMap::new();
        for url in render_needs.images {
            let url_arc: Arc<str> = Arc::from(url.as_str());
            if let Some(cached) = self.image_cache.get(&url_arc) {
                images.insert(url_arc, cached.clone());
                continue;
            }
            match self.load_image_asset(&url) {
                Ok(Some(src)) => {
                    self.image_cache.insert(Arc::clone(&url_arc), src.clone());
                    images.insert(url_arc, src);
                }
                Ok(None) => {
                    // data: URL under 1 MB — let Takumi decode it or decode here
                }
                Err(e) => {
                    self.diagnostics.push(e.to_diagnostic(None));
                    return Err(e);
                }
            }
        }

        let opts = RenderOptions::builder()
            .viewport(viewport)
            .node(parsed.node)
            .fonts(&self.fonts)
            .stylesheet(stylesheet)
            .images(images)
            .time_ms(time_ms)
            .build();

        let bitmap = render(opts).map_err(|e| HtmlError::Render(format!("takumi render: {e}")))?;
        let elapsed = started.elapsed();
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
        self.measured_render_ms = Some(elapsed_ms);

        if !self.logged_cost {
            self.logged_cost = true;
            tracing::info!(
                widget = %self.widget.manifest.id,
                width = self.screen.width,
                height = self.screen.height,
                render_ms = format_args!("{elapsed_ms:.2}"),
                plan = ?self.animation_plan,
                "html widget initial render cost"
            );
        }

        if elapsed > RENDER_TIMEOUT {
            tracing::warn!(
                widget = %self.widget.manifest.id,
                elapsed_ms = elapsed.as_millis(),
                "html widget render exceeded 200ms budget"
            );
        }

        let w = bitmap.width();
        let h = bitmap.height();
        let raw = bitmap.into_raw();
        let mut rgba = RgbaImage::from_raw(w, h, raw)
            .ok_or_else(|| HtmlError::Render("invalid bitmap buffer size".into()))?;

        if self.screen.round {
            apply_round_mask(&mut rgba);
        }

        Ok(rgba)
    }

    /// Renders (or retrieves from cache) an [`EncodedImage`] for hardware display playback.
    ///
    /// On error, logs the error with line number, records diagnostics, and returns the last good
    /// frame if one exists so the screen never blanks.
    pub fn frame(
        &mut self,
        ctx: &TemplateContext,
        info: &DisplayInfo,
        rotation: u16,
        time_ms: u64,
    ) -> Result<Arc<EncodedImage>> {
        let data_key = self.data_key(ctx);

        match self.animation_plan {
            AnimationPlan::Static => {
                if let Some((k, img)) = &self.last_static {
                    if *k == data_key {
                        return Ok(Arc::clone(img));
                    }
                }
            }
            AnimationPlan::Periodic { cycle_ms } => {
                let count = ((cycle_ms as f64 * f64::from(self.effective_fps)) / 1000.0)
                    .round()
                    .max(1.0) as usize;
                let idx = ((time_ms % cycle_ms) * count as u64 / cycle_ms) as usize % count;
                if let Some(entry) = self.cycle_cache.iter().find(|e| e.data_key == data_key) {
                    if entry.frames.len() == count {
                        if let Some(Some(img)) = entry.frames.get(idx) {
                            return Ok(Arc::clone(img));
                        }
                    }
                }
                let sample_t = (idx as u64 * cycle_ms) / count as u64;
                return match self.render_and_encode(ctx, info, rotation, sample_t) {
                    Ok(encoded) => {
                        self.store_cycle_frame(data_key, count, idx, Arc::clone(&encoded));
                        self.last_good_frame = Some(Arc::clone(&encoded));
                        Ok(encoded)
                    }
                    Err(e) => self.handle_frame_error(e),
                };
            }
            AnimationPlan::Continuous => {}
        }

        match self.render_and_encode(ctx, info, rotation, time_ms) {
            Ok(encoded) => {
                if self.animation_plan == AnimationPlan::Static {
                    self.last_static = Some((data_key, Arc::clone(&encoded)));
                }
                self.last_good_frame = Some(Arc::clone(&encoded));
                Ok(encoded)
            }
            Err(e) => self.handle_frame_error(e),
        }
    }

    fn store_cycle_frame(
        &mut self,
        data_key: u64,
        count: usize,
        idx: usize,
        frame: Arc<EncodedImage>,
    ) {
        if let Some(pos) = self
            .cycle_cache
            .iter()
            .position(|e| e.data_key == data_key && e.frames.len() == count)
        {
            self.cycle_cache[pos].frames[idx] = Some(frame);
            return;
        }
        if self.cycle_cache.len() >= CYCLE_CACHE_CAP {
            self.cycle_cache.remove(0);
        }
        let mut frames = vec![None; count];
        frames[idx] = Some(frame);
        self.cycle_cache.push(CycleEntry { data_key, frames });
    }

    fn handle_frame_error(&mut self, err: HtmlError) -> Result<Arc<EncodedImage>> {
        tracing::warn!(
            widget = %self.widget.manifest.id,
            line = ?err.line(),
            "html render error: {err}"
        );
        self.diagnostics
            .push(err.to_diagnostic(Some("widget.html")));
        if let Some(last) = &self.last_good_frame {
            Ok(Arc::clone(last))
        } else {
            Err(err)
        }
    }

    fn render_and_encode(
        &mut self,
        ctx: &TemplateContext,
        info: &DisplayInfo,
        rotation: u16,
        time_ms: u64,
    ) -> Result<Arc<EncodedImage>> {
        let rgba = self.render_rgba(ctx, time_ms)?;
        let rgb = flatten_rgba_to_rgb(&rgba);
        let total_rot = (rotation + info.rotation_offset) % 360;
        let rotated = match total_rot {
            90 => image::imageops::rotate90(&rgb),
            180 => image::imageops::rotate180(&rgb),
            270 => image::imageops::rotate270(&rgb),
            _ => rgb,
        };
        let encoded = zerorgb_display::encode(info, &rotated)
            .map_err(|e| HtmlError::Render(e.to_string()))?;
        Ok(Arc::new(encoded))
    }

    fn load_image_asset(&self, url: &str) -> Result<Option<ImageSource>> {
        let Some(rel) = validate_asset_url(url)? else {
            return Ok(None);
        };
        let Some(dir) = &self.widget.dir else {
            return Err(HtmlError::NotFound(format!(
                "cannot load relative asset '{url}' without widget directory"
            )));
        };
        let path = resolve_asset_path(dir, &rel.to_string_lossy())?;
        let bytes = std::fs::read(&path).map_err(|e| {
            HtmlError::InvalidWidget(format!("missing asset '{}': {e}", rel.display()))
        })?;

        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
        {
            if let Ok(dec) = GifDecoder::new(Cursor::new(&bytes)) {
                let frames: Vec<_> = dec.into_frames().take(2).collect();
                if frames.len() > 1 {
                    let src = ImageSource::from_bytes(&bytes)
                        .map_err(|e| HtmlError::Render(format!("decode gif '{url}': {e}")))?;
                    return Ok(Some(src));
                }
            }
        }

        let src = ImageSource::from_bytes(&bytes)
            .map_err(|e| HtmlError::Render(format!("decode image '{url}': {e}")))?;
        Ok(Some(src))
    }
}

/// Flattens straight-alpha RGBA onto solid black.
pub fn flatten_rgba_to_rgb(rgba: &RgbaImage) -> image::RgbImage {
    let (w, h) = rgba.dimensions();
    let mut out = image::RgbImage::new(w, h);
    for (src, dst) in rgba.pixels().zip(out.pixels_mut()) {
        let a = u16::from(src[3]);
        dst[0] = ((u16::from(src[0]) * a) / 255) as u8;
        dst[1] = ((u16::from(src[1]) * a) / 255) as u8;
        dst[2] = ((u16::from(src[2]) * a) / 255) as u8;
    }
    out
}

/// Zeroes pixels outside the inscribed circle for round LCD panels.
pub fn apply_round_mask(rgba: &mut RgbaImage) {
    let (w, h) = rgba.dimensions();
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let r = w.min(h) as f32 * 0.5;
    let r2 = r * r;
    for y in 0..h {
        let dy = y as f32 + 0.5 - cy;
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            if dx * dx + dy * dy > r2 {
                rgba.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
}

/// Encodes an `RgbaImage` (flattened onto black) to JPEG bytes.
pub fn encode_rgba_jpeg(rgba: &RgbaImage, quality: u8) -> Result<Vec<u8>> {
    let rgb = flatten_rgba_to_rgb(rgba);
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
    enc.encode_image(&rgb)
        .map_err(|e| crate::error::HtmlError::Render(format!("jpeg encode: {e}")))?;
    Ok(buf)
}

/// Encodes an `RgbaImage` to lossless RGBA PNG bytes.
pub fn encode_rgba_png(rgba: &RgbaImage) -> Result<Vec<u8>> {
    use image::ImageEncoder as _;
    let mut buf = Vec::new();
    let enc = image::codecs::png::PngEncoder::new_with_quality(
        &mut buf,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Sub,
    );
    enc.write_image(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| crate::error::HtmlError::Render(format!("png encode: {e}")))?;
    Ok(buf)
}

/// Renders a widget preview to JPEG bytes, returning `(jpeg_bytes, diagnostics)`.
#[cfg(feature = "engine")]
pub fn preview_html_jpeg(
    widget: WidgetPackage,
    ctx: &TemplateContext,
    time_ms: u64,
    quality: u8,
) -> Result<(Vec<u8>, Vec<Diagnostic>)> {
    let mut renderer = HtmlRenderer::new(widget, ctx.screen.clone(), 10)?;
    let rgba = renderer.render_rgba(ctx, time_ms)?;
    let buf = encode_rgba_jpeg(&rgba, quality)?;
    Ok((buf, renderer.diagnostics().to_vec()))
}
