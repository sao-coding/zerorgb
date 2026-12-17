//! Effect plugins: Luau scripts that draw one zone each (`manifest.json` + `main.lua`).
//!
//! The script API follows the Skydimo effect plugins so their scripts run with few edits (see
//! `plugins/effects/PORTING.md`):
//!
//! * `plugin.on_init()`, `plugin.on_params(p)`, `plugin.on_tick(t, buffer, width, height)`,
//!   `plugin.on_shutdown()`;
//! * `buffer:len()`, `buffer:set(i, r, g, b)` (1-based), `buffer:set_hsv(i, h, s, v)`;
//! * `host.hsv_to_rgb(h, s, v)`, `os.time/clock/date`, `math.pow/atan2`, `unpack`;
//! * `audio.capture(avg)` (permission `audio:capture`), `screen.capture(w, h)`
//!   (`screen:capture`), `media.album_art(w, h)` (`media:album_art`, always `nil`);
//! * `require("lib/x")` / `require("lib.x")` for the plugin's own `.lua` files.
//!
//! Every zone running an effect gets its own VM. `on_tick` is called at 60 Hz of effect time
//! (several times per rendered frame when the frame rate is lower), since the scripts count
//! frames, not seconds.

mod instance;
pub mod layout;

use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zerorgb_core::lighting::{EffectDescriptor, EffectParams};
use zerorgb_core::params::{
    EffectMeta, Localized, ParamDependency, ParamKind, ParamOption, ParamSpec,
};
use zerorgb_engine::effects::{Effect, EffectProvider};
use zerorgb_engine::signals::SignalKind;

pub use instance::EffectInstance;

/// Prefix of every plugin effect id (`fx.Comet`).
pub const EFFECT_ID_PREFIX: &str = "fx.";

#[derive(Debug, Deserialize)]
struct RawManifest {
    id: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default = "default_entry")]
    entry: String,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    replaces: Vec<String>,
    #[serde(default)]
    params: Vec<RawParam>,
}

fn default_entry() -> String {
    "main.lua".into()
}

#[derive(Debug, Deserialize)]
struct RawParam {
    key: String,
    kind: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    default: serde_json::Value,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    step: Option<f64>,
    #[serde(default)]
    options: Vec<RawOption>,
    #[serde(default, rename = "minCount")]
    min_count: Option<u32>,
    #[serde(default, rename = "maxCount")]
    max_count: Option<u32>,
    #[serde(default, rename = "fixedCount")]
    fixed_count: Option<u32>,
    #[serde(default)]
    dependency: Option<RawDependency>,
}

#[derive(Debug, Deserialize)]
struct RawOption {
    label: String,
    value: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct RawDependency {
    key: String,
    equals: serde_json::Value,
}

/// One loaded effect plugin. Cheap to share; instances are created per zone.
pub struct EffectPlugin {
    pub id: String,
    /// Where it was loaded from: a directory, or `None` for the plugins built into the app.
    pub dir: Option<PathBuf>,
    pub permissions: Vec<String>,
    pub descriptor: EffectDescriptor,
    entry_name: String,
    entry: String,
    /// `lib/color` -> source of `lib/color.lua`.
    modules: Arc<HashMap<String, String>>,
    signals: &'static [SignalKind],
}

impl EffectPlugin {
    pub fn has_permission(&self, p: &str) -> bool {
        self.permissions.iter().any(|x| x == p)
    }

    pub fn specs(&self) -> &[ParamSpec] {
        self.descriptor
            .meta
            .as_deref()
            .map_or(&[], |m| m.params.as_slice())
    }

    /// A fresh instance; fails when the script does not load or `on_init` errors.
    pub fn instantiate(&self, params: &EffectParams) -> Result<EffectInstance, String> {
        EffectInstance::new(self, params)
    }
}

/// Every effect plugin found, plus the ones that failed to load.
#[derive(Default)]
pub struct EffectRegistry {
    pub plugins: Vec<Arc<EffectPlugin>>,
    /// `(directory name, error)` of plugins that did not load.
    pub errors: Vec<(String, String)>,
}

impl EffectRegistry {
    pub fn get(&self, effect_id: &str) -> Option<&Arc<EffectPlugin>> {
        self.plugins.iter().find(|p| p.descriptor.id == effect_id)
    }
}

impl EffectProvider for EffectRegistry {
    fn effects(&self) -> Vec<EffectDescriptor> {
        self.plugins.iter().map(|p| p.descriptor.clone()).collect()
    }

    fn create(&self, id: &str, params: &EffectParams) -> Option<Result<Box<dyn Effect>, String>> {
        let p = self.get(id)?;
        Some(
            p.instantiate(params)
                .map(|i| Box::new(i) as Box<dyn Effect>),
        )
    }
}

/// The first-party effects compiled into the app (`plugins/effects`).
static BUNDLED: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../plugins/effects");

/// Where an effect plugin's files come from.
enum Source<'a> {
    Fs(&'a Path),
    Embedded(&'a include_dir::Dir<'static>),
}

impl Source<'_> {
    fn read(&self, rel: &str) -> Result<String, String> {
        match self {
            Source::Fs(dir) => std::fs::read_to_string(dir.join(rel))
                .map_err(|e| format!("cannot read {rel}: {e}")),
            Source::Embedded(dir) => dir
                .get_file(format!("{}/{rel}", dir.path().display()))
                .or_else(|| dir.get_file(rel))
                .and_then(|f| f.contents_utf8())
                .map(str::to_owned)
                .ok_or_else(|| format!("cannot read {rel}")),
        }
    }

    /// Relative paths (`/`-separated) of every file under `prefix` (`""` = everything).
    fn files(&self, prefix: &str) -> Vec<String> {
        let mut out = Vec::new();
        match self {
            Source::Fs(dir) => walk_fs(dir, dir, &mut out),
            Source::Embedded(dir) => walk_embedded(dir, dir.path(), &mut out),
        }
        out.retain(|p| p.starts_with(prefix));
        out.sort();
        out
    }
}

fn walk_fs(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            walk_fs(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn walk_embedded(dir: &include_dir::Dir<'_>, base: &Path, out: &mut Vec<String>) {
    for f in dir.files() {
        if let Ok(rel) = f.path().strip_prefix(base) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    for d in dir.dirs() {
        walk_embedded(d, base, out);
    }
}

/// The effects built into the app, then the effects found in `dirs` (and `<dir>/effects`),
/// where a later one replaces an earlier one with the same id.
pub fn load_effects(dirs: &[PathBuf]) -> EffectRegistry {
    let mut reg = load_bundled_effects();
    let mut all: Vec<PathBuf> = Vec::new();
    for d in dirs {
        all.push(d.clone());
        all.push(d.join("effects"));
    }
    let on_disk = load_effect_plugins(&all);
    for p in on_disk.plugins {
        reg.plugins.retain(|o| o.id != p.id);
        reg.plugins.push(p);
    }
    reg.errors.extend(on_disk.errors);
    reg.plugins.sort_by(|a, b| a.id.cmp(&b.id));
    reg
}

/// Only the effects built into the app.
pub fn load_bundled_effects() -> EffectRegistry {
    let mut reg = EffectRegistry::default();
    for d in BUNDLED.dirs() {
        let name = d
            .path()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match load_source(&Source::Embedded(d), None) {
            Ok(Some(p)) => reg.plugins.push(Arc::new(p)),
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("bundled effect {name}: {e}");
                reg.errors.push((name, e));
            }
        }
    }
    reg.plugins.sort_by(|a, b| a.id.cmp(&b.id));
    reg
}

/// Scan each dir for subdirectories holding a `manifest.json` of `"type": "effect"`. A later
/// dir replaces an earlier plugin with the same id. Never fails as a whole.
pub fn load_effect_plugins(dirs: &[PathBuf]) -> EffectRegistry {
    let mut reg = EffectRegistry::default();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut subs: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join("manifest.json").is_file())
            .collect();
        subs.sort();
        for sub in subs {
            match load_source(&Source::Fs(&sub), Some(sub.clone())) {
                Ok(Some(p)) => {
                    reg.plugins.retain(|o| o.id != p.id);
                    reg.plugins.push(Arc::new(p));
                }
                Ok(None) => {}
                Err(e) => {
                    let name = sub
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    tracing::warn!("effect plugin {name}: {e}");
                    reg.errors.push((name, e));
                }
            }
        }
    }
    reg.plugins.sort_by(|a, b| a.id.cmp(&b.id));
    reg
}

fn load_source(src: &Source<'_>, dir: Option<PathBuf>) -> Result<Option<EffectPlugin>, String> {
    let text = src.read("manifest.json")?;
    let m: RawManifest =
        serde_json::from_str(&text).map_err(|e| format!("invalid manifest.json: {e}"))?;
    if m.kind != "effect" {
        return Ok(None);
    }
    if m.id.is_empty()
        || !m
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("invalid effect id {:?}", m.id));
    }
    let entry = src.read(&m.entry)?;
    let mut modules = HashMap::new();
    for rel in src.files("") {
        let is_lua = Path::new(&rel).extension().is_some_and(|x| x == "lua");
        if rel == m.entry || !is_lua || rel.starts_with("locales/") {
            continue;
        }
        modules.insert(rel.trim_end_matches(".lua").to_owned(), src.read(&rel)?);
    }
    let locales = read_locales(src);
    let tr = |key: &str| -> Localized {
        let mut out = Localized::new();
        for (lang, table) in &locales {
            if let Some(v) = table.get(key) {
                out.insert(lang.clone(), v.clone());
            }
        }
        if out.is_empty() {
            out.insert("en".into(), key.to_owned());
        }
        out
    };
    let mut params = Vec::new();
    for p in &m.params {
        params.push(convert_param(p, &tr)?);
    }
    let has = |perm: &str| m.permissions.iter().any(|x| x == perm);
    let signals: &'static [SignalKind] = match (has("audio:capture"), has("screen:capture")) {
        (false, false) => &[],
        (true, false) => &[SignalKind::AudioSpectrum],
        (false, true) => &[SignalKind::ScreenGrid],
        (true, true) => &[SignalKind::AudioSpectrum, SignalKind::ScreenGrid],
    };
    if has("screen:capture") {
        params.extend(screen_source_specs());
    }
    if has("audio:capture") {
        params.push(audio_source_spec());
    }
    let names = tr(&m.name);
    let id = format!("{EFFECT_ID_PREFIX}{}", m.id);
    let descriptor = EffectDescriptor {
        id: id.clone(),
        name: names.get("en").cloned().unwrap_or_else(|| m.id.clone()),
        color_count: 0,
        uses_speed: false,
        uses_smoothness: false,
        meta: Some(Box::new(EffectMeta {
            plugin: m.id.clone(),
            names,
            descriptions: tr(&m.description),
            categories: tr(&m.category),
            icon: m.icon.clone(),
            replaces: m.replaces.clone(),
            params,
        })),
    };
    let _ = &m.version;
    Ok(Some(EffectPlugin {
        id: m.id,
        dir,
        permissions: m.permissions,
        descriptor,
        entry_name: m.entry,
        entry,
        modules: Arc::new(modules),
        signals,
    }))
}

/// `locale -> flattened dotted key -> text`; `en-US` is stored as `en`.
fn read_locales(src: &Source<'_>) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for rel in src.files("locales/") {
        let Some(stem) = rel
            .strip_prefix("locales/")
            .and_then(|f| f.strip_suffix(".json"))
        else {
            continue;
        };
        let lang = if stem == "en-US" { "en" } else { stem };
        let Ok(text) = src.read(&rel) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut flat = BTreeMap::new();
        flatten("", &v, &mut flat);
        out.insert(lang.to_owned(), flat);
    }
    out
}

fn flatten(prefix: &str, v: &serde_json::Value, out: &mut BTreeMap<String, String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, v) in m {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&key, v, out);
            }
        }
        serde_json::Value::String(s) => {
            out.insert(prefix.to_owned(), s.clone());
        }
        _ => {}
    }
}

fn convert_param(p: &RawParam, tr: &dyn Fn(&str) -> Localized) -> Result<ParamSpec, String> {
    let kind = match p.kind.as_str() {
        "slider" => ParamKind::Slider,
        "range-slider" | "range" => ParamKind::Range,
        "toggle" => ParamKind::Toggle,
        "select" => ParamKind::Select,
        "color" => ParamKind::Color,
        "multi-color" | "colors" => ParamKind::Colors,
        other => return Err(format!("param {}: unknown kind {other:?}", p.key)),
    };
    let (min_count, max_count) = match p.fixed_count {
        Some(n) => (Some(n), Some(n)),
        None => (p.min_count, p.max_count),
    };
    Ok(ParamSpec {
        key: p.key.clone(),
        kind,
        label: tr(&p.label),
        group: p.group.as_deref().map(tr),
        default: p.default.clone(),
        min: p.min,
        max: p.max,
        step: p.step,
        options: p
            .options
            .iter()
            .map(|o| ParamOption {
                value: o.value.clone(),
                label: tr(&o.label),
            })
            .collect(),
        min_count,
        max_count,
        depends_on: p.dependency.as_ref().map(|d| ParamDependency {
            key: d.key.clone(),
            equals: d.equals.clone(),
        }),
    })
}

fn loc(pairs: &[(&str, &str)]) -> Localized {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// `screen:capture` effects always get a monitor and a capture-region parameter.
fn screen_source_specs() -> Vec<ParamSpec> {
    let group = loc(&[
        ("en", "Capture source"),
        ("zh-TW", "擷取來源"),
        ("zh-CN", "捕获来源"),
        ("ja", "キャプチャ元"),
    ]);
    let base = |key: &str, kind, label, default| ParamSpec {
        key: key.into(),
        kind,
        label,
        group: Some(group.clone()),
        default,
        min: None,
        max: None,
        step: None,
        options: Vec::new(),
        min_count: None,
        max_count: None,
        depends_on: None,
    };
    vec![
        base(
            "display",
            ParamKind::Display,
            loc(&[
                ("en", "Monitor"),
                ("zh-TW", "螢幕"),
                ("zh-CN", "显示器"),
                ("ja", "モニター"),
            ]),
            serde_json::Value::Null,
        ),
        base(
            "region",
            ParamKind::Rect,
            loc(&[
                ("en", "Capture region (px, 0 = whole screen)"),
                ("zh-TW", "擷取範圍 (像素，0 = 整個螢幕)"),
                ("zh-CN", "捕获范围 (像素，0 = 整个屏幕)"),
                ("ja", "キャプチャ範囲 (px、0 = 全画面)"),
            ]),
            serde_json::json!({"preset": "full", "x": 0, "y": 0, "w": 0, "h": 0}),
        ),
    ]
}

/// `audio:capture` effects always get an audio source parameter.
fn audio_source_spec() -> ParamSpec {
    ParamSpec {
        key: "audioSource".into(),
        kind: ParamKind::AudioSource,
        label: loc(&[
            ("en", "Audio source"),
            ("zh-TW", "音訊來源"),
            ("zh-CN", "音频来源"),
            ("ja", "オーディオソース"),
        ]),
        group: Some(loc(&[
            ("en", "Audio source"),
            ("zh-TW", "音訊來源"),
            ("zh-CN", "音频来源"),
            ("ja", "オーディオソース"),
        ])),
        default: serde_json::Value::Null,
        min: None,
        max: None,
        step: None,
        options: Vec::new(),
        min_count: None,
        max_count: None,
        depends_on: None,
    }
}
