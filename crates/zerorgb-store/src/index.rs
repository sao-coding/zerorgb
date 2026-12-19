//! The plugin index: format, deterministic packaging, signature check, version rules.

use crate::error::StoreError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;

/// `schema` value written by this version of the tooling.
pub const SCHEMA: u32 = 1;

/// Top level directories of a plugin that never go into a package (golden tests, dev tools).
pub const EXCLUDED_TOP_DIRS: &[&str] = &["tests", "tools"];

/// Most files a plugin package may hold.
pub const MAX_FILES: usize = 2000;
/// Most uncompressed bytes a plugin package may hold.
pub const MAX_UNPACKED_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum size of a widget or design `.zip` package (20 MB).
pub const MAX_PACKAGE_ZIP_BYTES: usize = 20 * 1024 * 1024;
/// Maximum size of a `preview.png` file (1 MB).
pub const MAX_PREVIEW_PNG_BYTES: usize = 1024 * 1024;

/// Extensions forbidden inside widget and design packages.
pub const FORBIDDEN_PACKAGE_EXTENSIONS: &[&str] = &[
    "exe", "dll", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi",
    "msp", "scr", "com", "pif", "sh", "bash", "zsh", "so", "dylib", "app", "jar", "py", "rb",
];

/// Fixed modification time of every zip entry (the zip format cannot go below 1980).
const ZIP_MTIME: (u16, u8, u8, u8, u8, u8) = (2020, 1, 1, 0, 0, 0);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    #[default]
    Plugin,
    Widget,
    Design,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreWidgetSize {
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DesignTarget {
    Size { width: u32, height: u32 },
    Aspect { aspect: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignWidgetDep {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetIndexEntry {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub description: BTreeMap<String, String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub default_size: StoreWidgetSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_size: Option<StoreWidgetSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    pub min_app_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignIndexEntry {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub description: BTreeMap<String, String>,
    #[serde(default)]
    pub targets: Vec<DesignTarget>,
    #[serde(default)]
    pub widgets: Vec<DesignWidgetDep>,
    pub min_app_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StoreItem {
    Widget(WidgetIndexEntry),
    Design(DesignIndexEntry),
}

impl StoreItem {
    pub fn kind(&self) -> PackageKind {
        match self {
            StoreItem::Widget(_) => PackageKind::Widget,
            StoreItem::Design(_) => PackageKind::Design,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            StoreItem::Widget(w) => &w.id,
            StoreItem::Design(d) => &d.id,
        }
    }

    pub fn version(&self) -> &str {
        match self {
            StoreItem::Widget(w) => &w.version,
            StoreItem::Design(d) => &d.version,
        }
    }

    pub fn content_hash(&self) -> &str {
        match self {
            StoreItem::Widget(w) => &w.content_hash,
            StoreItem::Design(d) => &d.content_hash,
        }
    }
}

/// Deserialize `items`, silently ignoring entries whose `kind` is unknown to this app version.
fn deserialize_store_items<'de, D>(deserializer: D) -> Result<Vec<StoreItem>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Vec<serde_json::Value> = Vec::deserialize(deserializer)?;
    let mut out = Vec::with_capacity(raw.len());
    for val in raw {
        let kind = val.get("kind").and_then(|k| k.as_str());
        if let Some("widget" | "design") = kind {
            let item: StoreItem = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
            out.push(item);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub schema: u32,
    /// RFC 3339 UTC.
    pub generated_at: String,
    pub plugins: Vec<IndexEntry>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_store_items"
    )]
    pub items: Vec<StoreItem>,
}

impl Index {
    pub fn widgets(&self) -> impl Iterator<Item = &WidgetIndexEntry> {
        self.items.iter().filter_map(|i| match i {
            StoreItem::Widget(w) => Some(w),
            StoreItem::Design(_) => None,
        })
    }

    pub fn designs(&self) -> impl Iterator<Item = &DesignIndexEntry> {
        self.items.iter().filter_map(|i| match i {
            StoreItem::Design(d) => Some(d),
            StoreItem::Widget(_) => None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub id: String,
    pub name: String,
    /// Localized names (`plugin.name` of `locales/<locale>.json`), keyed by locale.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    pub version: String,
    pub api: String,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// The plugin's `[[match]]` rules.
    #[serde(rename = "match", default)]
    pub matches: Vec<MatchEntry>,
    /// Localized descriptions (`plugin.description` of `locales/<locale>.json`), keyed by locale.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub description: BTreeMap<String, String>,
    /// Oldest app version that can run the plugin.
    pub min_app_version: String,
    pub url: String,
    /// Hex sha256 of the zip.
    pub sha256: String,
    /// Zip size in bytes.
    pub size: u64,
    /// Hex sha256 over the package's file list (path + content), independent of the zip encoder.
    /// Used to tell "files changed" from "same files" when checking version bumps.
    pub content_hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Hid,
    Usb,
    I2c,
    Serial,
}

/// Product id of a match rule: exact, or `"*"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PidSpec {
    Exact(u16),
    Any(String),
}

/// One `[[match]]` rule, as in `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub vid: u16,
    pub pid: PidSpec,
    #[serde(default)]
    pub transport: Transport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_page: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsys_vid: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsys_pid: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u8>,
}

/// The parts of `plugin.toml` the index copies.
#[derive(Debug, Deserialize)]
pub struct ManifestLite {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: String,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(rename = "match", default)]
    pub matches: Vec<MatchEntry>,
    #[serde(default)]
    pub min_app_version: Option<String>,
}

impl ManifestLite {
    pub fn parse(text: &str) -> Result<Self, StoreError> {
        let m: ManifestLite =
            toml::from_str(text).map_err(|e| StoreError::Package(format!("plugin.toml: {e}")))?;
        if !valid_plugin_id(&m.id) {
            return Err(StoreError::Package(format!("invalid plugin id {:?}", m.id)));
        }
        parse_version(&m.version)?;
        Ok(m)
    }
}

/// Plugin ids become directory names: letters, digits, `.`, `_`, `-`, 1..=64, no leading dot.
pub fn valid_plugin_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Widget / design ids become directory names: `[a-zA-Z0-9_-]{1,80}`.
pub fn valid_package_id(id: &str) -> bool {
    (1..=80).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

pub fn has_forbidden_extension(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    ext.is_some_and(|e| FORBIDDEN_PACKAGE_EXTENSIONS.contains(&e.as_str()))
}

/// Validates package files for widget/design rules: safe paths, no executables,
/// unpacked size <= 20 MB, and `preview.png` <= 1 MB if present.
pub fn check_package_files(files: &[PackageFile]) -> Result<(), StoreError> {
    let mut total_bytes: u64 = 0;
    for f in files {
        if f.path.is_empty()
            || f.path.starts_with('/')
            || f.path.contains('\\')
            || f.path.contains(':')
            || f.path
                .split('/')
                .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Err(StoreError::Package(format!("unsafe path {:?}", f.path)));
        }
        if has_forbidden_extension(&f.path) {
            return Err(StoreError::Package(format!(
                "executable or script file not allowed: {}",
                f.path
            )));
        }
        if f.path == "preview.png" && f.data.len() > MAX_PREVIEW_PNG_BYTES {
            return Err(StoreError::Package(format!(
                "preview.png exceeds {} bytes limit ({} bytes)",
                MAX_PREVIEW_PNG_BYTES,
                f.data.len()
            )));
        }
        total_bytes = total_bytes.saturating_add(f.data.len() as u64);
        if total_bytes > MAX_PACKAGE_ZIP_BYTES as u64 {
            return Err(StoreError::Package(format!(
                "package exceeds {} MB limit",
                MAX_PACKAGE_ZIP_BYTES / (1024 * 1024)
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct WidgetManifestLite {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_pkg_version")]
    pub version: String,
    #[serde(default)]
    pub license: String,
    #[serde(default = "default_widget_size")]
    pub default_size: StoreWidgetSize,
    #[serde(default)]
    pub min_size: Option<StoreWidgetSize>,
    #[serde(default)]
    pub aspect: Option<f32>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
}

fn default_pkg_version() -> String {
    "1.0.0".to_owned()
}

fn default_widget_size() -> StoreWidgetSize {
    StoreWidgetSize { w: 200, h: 200 }
}

impl WidgetManifestLite {
    pub fn parse(bytes: &[u8]) -> Result<Self, StoreError> {
        let m: Self = serde_json::from_slice(bytes)
            .map_err(|e| StoreError::Package(format!("widget.json: {e}")))?;
        if !valid_package_id(&m.id) {
            return Err(StoreError::Package(format!("invalid widget id {:?}", m.id)));
        }
        parse_version(&m.version)?;
        if m.license.trim().is_empty() {
            return Err(StoreError::Package(format!(
                "widget {:?}: missing license",
                m.id
            )));
        }
        if m.default_size.w == 0 || m.default_size.h == 0 {
            return Err(StoreError::Package(format!(
                "widget {:?}: default_size must be non-zero",
                m.id
            )));
        }
        Ok(m)
    }
}

#[derive(Debug, Deserialize)]
pub struct DesignManifestLite {
    pub id: String,
    pub name: String,
    #[serde(default = "default_pkg_version")]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub targets: Vec<DesignTarget>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default)]
    pub widgets: Vec<serde_json::Value>,
}

impl DesignManifestLite {
    pub fn parse(bytes: &[u8]) -> Result<Self, StoreError> {
        let m: Self = serde_json::from_slice(bytes)
            .map_err(|e| StoreError::Package(format!("design.json: {e}")))?;
        if !valid_package_id(&m.id) {
            return Err(StoreError::Package(format!("invalid design id {:?}", m.id)));
        }
        parse_version(&m.version)?;
        if m.license.trim().is_empty() {
            return Err(StoreError::Package(format!(
                "design {:?}: missing license",
                m.id
            )));
        }
        Ok(m)
    }

    /// Unique HTML widget dependencies referenced in `widgets[]`.
    pub fn widget_deps(&self) -> Vec<DesignWidgetDep> {
        let mut deps: Vec<DesignWidgetDep> = Vec::new();
        for w in &self.widgets {
            let Some(kind) = w.get("kind") else {
                continue;
            };
            if kind.get("type").and_then(|v| v.as_str()) != Some("html") {
                continue;
            }
            let Some(wid) = kind.get("widget").and_then(|v| v.as_str()) else {
                continue;
            };
            if deps.iter().any(|d| d.id == wid) {
                continue;
            }
            let version = kind
                .get("version")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            deps.push(DesignWidgetDep {
                id: wid.to_owned(),
                version,
            });
        }
        deps
    }
}

pub fn parse_version(v: &str) -> Result<semver::Version, StoreError> {
    semver::Version::parse(v).map_err(|e| StoreError::Version(format!("{v:?}: {e}")))
}

/// Is `candidate` strictly newer than `current`? Unparsable versions are never newer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (
        semver::Version::parse(candidate),
        semver::Version::parse(current),
    ) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

// ---------------------------------------------------------------------------------------------
// Packaging
// ---------------------------------------------------------------------------------------------

/// One package file: path relative to the plugin folder, `/` separated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFile {
    pub path: String,
    pub data: Vec<u8>,
}

/// Collect the files of a plugin folder, sorted by path. Excludes [`EXCLUDED_TOP_DIRS`] and
/// hidden entries; refuses symlinks.
pub fn collect_files(dir: &Path) -> Result<Vec<PackageFile>, StoreError> {
    fn walk(
        base: &Path,
        dir: &Path,
        top: bool,
        out: &mut Vec<PackageFile>,
    ) -> Result<(), StoreError> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let ty = entry.file_type()?;
            if ty.is_symlink() {
                return Err(StoreError::Package(format!(
                    "symlink in plugin: {}",
                    entry.path().display()
                )));
            }
            if ty.is_dir() {
                if top && EXCLUDED_TOP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                walk(base, &entry.path(), false, out)?;
            } else {
                let rel = entry
                    .path()
                    .strip_prefix(base)
                    .map_err(|e| StoreError::Package(e.to_string()))?
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(PackageFile {
                    path: rel,
                    data: std::fs::read(entry.path())?,
                });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, true, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    if out.len() > MAX_FILES {
        return Err(StoreError::Package("too many files".into()));
    }
    Ok(out)
}

/// sha256 over `path \0 len \0 sha256(data) \n` of every (sorted) file.
pub fn content_hash(files: &[PackageFile]) -> String {
    let mut h = Sha256::new();
    for f in files {
        h.update(f.path.as_bytes());
        h.update([0]);
        h.update(f.data.len().to_string().as_bytes());
        h.update([0]);
        h.update(sha256_hex(&f.data).as_bytes());
        h.update(b"\n");
    }
    hex::encode(h.finalize())
}

/// Deterministic zip: files in the given order, fixed mtime, fixed permissions, deflate.
pub fn build_zip(files: &[PackageFile]) -> Result<Vec<u8>, StoreError> {
    let (y, mo, d, h, mi, s) = ZIP_MTIME;
    let mtime = zip::DateTime::from_date_and_time(y, mo, d, h, mi, s)
        .map_err(|e| StoreError::Package(e.to_string()))?;
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(mtime)
        .unix_permissions(0o644);
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for f in files {
        w.start_file(&f.path, opts)
            .map_err(|e| StoreError::Package(e.to_string()))?;
        w.write_all(&f.data)?;
    }
    Ok(w.finish()
        .map_err(|e| StoreError::Package(e.to_string()))?
        .into_inner())
}

/// Locale code → string for the dotted key `plugin.<field>` of `locales/<locale>.json`.
fn locale_strings(files: &[PackageFile], field: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for f in files {
        let Some(rest) = f.path.strip_prefix("locales/") else {
            continue;
        };
        let Some(locale) = rest.strip_suffix(".json") else {
            continue;
        };
        if locale.contains('/') {
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&f.data) {
            if let Some(s) = v
                .pointer(&format!("/plugin/{field}"))
                .and_then(|s| s.as_str())
            {
                out.insert(locale.to_owned(), s.to_owned());
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct BuildOptions {
    /// Directory URL the zips will be published under (no trailing slash needed).
    pub base_url: String,
    pub generated_at: String,
    /// `min_app_version` of plugins that do not declare one.
    pub default_min_app_version: String,
}

pub struct BuiltIndex {
    pub index: Index,
    /// `(file name, bytes)` of every zip, in index order.
    pub zips: Vec<(String, Vec<u8>)>,
    /// `(file name, bytes)` of every preview PNG.
    pub previews: Vec<(String, Vec<u8>)>,
}

/// Build the index and the packages for every `<plugins_dir>/*/plugin.toml`.
pub fn build_index(plugins_dir: &Path, opts: &BuildOptions) -> Result<BuiltIndex, StoreError> {
    build_full_index(Some(plugins_dir), None, None, &BTreeMap::new(), opts)
}

/// Collect files of a widget or design directory (no excluded top-level dirs; refuses hidden
/// entries and symlinks) and run [`check_package_files`].
pub fn collect_package_files(dir: &Path) -> Result<Vec<PackageFile>, StoreError> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<PackageFile>) -> Result<(), StoreError> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let ty = entry.file_type()?;
            if ty.is_symlink() {
                return Err(StoreError::Package(format!(
                    "symlink in package: {}",
                    entry.path().display()
                )));
            }
            if ty.is_dir() {
                walk(base, &entry.path(), out)?;
            } else {
                let rel = entry
                    .path()
                    .strip_prefix(base)
                    .map_err(|e| StoreError::Package(e.to_string()))?
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(PackageFile {
                    path: rel,
                    data: std::fs::read(entry.path())?,
                });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    if out.len() > MAX_FILES {
        return Err(StoreError::Package("too many files".into()));
    }
    check_package_files(&out)?;
    Ok(out)
}

/// Build the full store index across plugins, widgets, and designs.
pub fn build_full_index(
    plugins_dir: Option<&Path>,
    widgets_dir: Option<&Path>,
    designs_dir: Option<&Path>,
    extra_previews: &BTreeMap<(PackageKind, String), Vec<u8>>,
    opts: &BuildOptions,
) -> Result<BuiltIndex, StoreError> {
    parse_version(&opts.default_min_app_version)?;
    let base = opts.base_url.trim_end_matches('/');
    let mut plugins = Vec::new();
    let mut plugin_zips = Vec::new();

    if let Some(plugins_dir) = plugins_dir {
        let mut dirs: Vec<_> = std::fs::read_dir(plugins_dir)?
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().join("plugin.toml").is_file())
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let files = collect_files(&dir)?;
            let manifest_file = files
                .iter()
                .find(|f| f.path == "plugin.toml")
                .ok_or_else(|| StoreError::Package(format!("{}: no plugin.toml", dir.display())))?;
            let m = ManifestLite::parse(&String::from_utf8_lossy(&manifest_file.data))
                .map_err(|e| StoreError::Package(format!("{}: {e}", dir.display())))?;
            if plugins.iter().any(|p: &IndexEntry| p.id == m.id) {
                return Err(StoreError::Package(format!("duplicate plugin id {}", m.id)));
            }
            let min_app_version = m
                .min_app_version
                .clone()
                .unwrap_or_else(|| opts.default_min_app_version.clone());
            parse_version(&min_app_version)?;
            for r in &m.matches {
                if let PidSpec::Any(s) = &r.pid {
                    if s != "*" {
                        return Err(StoreError::Package(format!("{}: bad pid {s:?}", m.id)));
                    }
                }
            }
            let zip = build_zip(&files)?;
            let zip_name = format!("{}-{}.zip", m.id, m.version);
            plugins.push(IndexEntry {
                id: m.id.clone(),
                name: m.name.clone(),
                names: locale_strings(&files, "name"),
                version: m.version.clone(),
                api: m.api.clone(),
                license: m.license.clone(),
                permissions: m.permissions.clone(),
                matches: m.matches.clone(),
                description: locale_strings(&files, "description"),
                min_app_version,
                url: format!("{base}/{zip_name}"),
                sha256: sha256_hex(&zip),
                size: zip.len() as u64,
                content_hash: content_hash(&files),
            });
            plugin_zips.push((zip_name, zip));
        }
    }

    let mut order: Vec<usize> = (0..plugins.len()).collect();
    order.sort_by(|&a, &b| plugins[a].id.cmp(&plugins[b].id));
    let plugins_sorted = order.iter().map(|&i| plugins[i].clone()).collect();
    let mut zips: Vec<(String, Vec<u8>)> = order.iter().map(|&i| plugin_zips[i].clone()).collect();
    let mut items: Vec<StoreItem> = Vec::new();
    let mut previews: Vec<(String, Vec<u8>)> = Vec::new();

    let mut seen_widgets: Vec<String> = Vec::new();
    if let Some(widgets_dir) = widgets_dir {
        let mut dirs: Vec<_> = std::fs::read_dir(widgets_dir)?
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().join("widget.json").is_file())
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let files = collect_package_files(&dir)?;
            let manifest_file = files
                .iter()
                .find(|f| f.path == "widget.json")
                .ok_or_else(|| StoreError::Package(format!("{}: no widget.json", dir.display())))?;
            if !files.iter().any(|f| f.path == "widget.html") {
                return Err(StoreError::Package(format!(
                    "{}: missing widget.html",
                    dir.display()
                )));
            }
            let m = WidgetManifestLite::parse(&manifest_file.data)
                .map_err(|e| StoreError::Package(format!("{}: {e}", dir.display())))?;
            if seen_widgets.contains(&m.id) {
                return Err(StoreError::Package(format!("duplicate widget id {}", m.id)));
            }
            seen_widgets.push(m.id.clone());
            let min_app_version = m
                .min_app_version
                .clone()
                .unwrap_or_else(|| opts.default_min_app_version.clone());
            parse_version(&min_app_version)?;
            let zip = build_zip(&files)?;
            if zip.len() > MAX_PACKAGE_ZIP_BYTES {
                return Err(StoreError::Package(format!(
                    "{}: zip exceeds {} MB limit",
                    m.id,
                    MAX_PACKAGE_ZIP_BYTES / (1024 * 1024)
                )));
            }
            let zip_name = format!("widget-{}-{}.zip", m.id, m.version);
            let preview_data = files
                .iter()
                .find(|f| f.path == "preview.png")
                .map(|f| f.data.clone())
                .or_else(|| {
                    extra_previews
                        .get(&(PackageKind::Widget, m.id.clone()))
                        .cloned()
                });
            let preview_url = if let Some(png) = preview_data {
                if png.len() > MAX_PREVIEW_PNG_BYTES {
                    return Err(StoreError::Package(format!(
                        "{}: preview.png exceeds {} bytes",
                        m.id, MAX_PREVIEW_PNG_BYTES
                    )));
                }
                let preview_name = format!("widget-{}-{}-preview.png", m.id, m.version);
                previews.push((preview_name.clone(), png));
                Some(format!("{base}/{preview_name}"))
            } else {
                None
            };
            items.push(StoreItem::Widget(WidgetIndexEntry {
                id: m.id,
                name: m.name,
                names: BTreeMap::new(),
                version: m.version,
                author: m.author,
                license: m.license,
                description: BTreeMap::new(),
                tags: m.tags,
                default_size: m.default_size,
                min_size: m.min_size,
                aspect: m.aspect,
                fps: m.fps,
                min_app_version,
                preview_url,
                url: format!("{base}/{zip_name}"),
                sha256: sha256_hex(&zip),
                size: zip.len() as u64,
                content_hash: content_hash(&files),
            }));
            zips.push((zip_name, zip));
        }
    }

    let mut seen_designs: Vec<String> = Vec::new();
    if let Some(designs_dir) = designs_dir {
        let mut dirs: Vec<_> = std::fs::read_dir(designs_dir)?
            .filter_map(std::result::Result::ok)
            .filter(|e| e.path().join("design.json").is_file())
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let files = collect_package_files(&dir)?;
            let manifest_file = files
                .iter()
                .find(|f| f.path == "design.json")
                .ok_or_else(|| StoreError::Package(format!("{}: no design.json", dir.display())))?;
            let m = DesignManifestLite::parse(&manifest_file.data)
                .map_err(|e| StoreError::Package(format!("{}: {e}", dir.display())))?;
            if seen_designs.contains(&m.id) {
                return Err(StoreError::Package(format!("duplicate design id {}", m.id)));
            }
            seen_designs.push(m.id.clone());
            let min_app_version = m
                .min_app_version
                .clone()
                .unwrap_or_else(|| opts.default_min_app_version.clone());
            parse_version(&min_app_version)?;
            let widgets = m.widget_deps();
            let zip = build_zip(&files)?;
            if zip.len() > MAX_PACKAGE_ZIP_BYTES {
                return Err(StoreError::Package(format!(
                    "{}: zip exceeds {} MB limit",
                    m.id,
                    MAX_PACKAGE_ZIP_BYTES / (1024 * 1024)
                )));
            }
            let zip_name = format!("design-{}-{}.zip", m.id, m.version);
            let preview_data = files
                .iter()
                .find(|f| f.path == "preview.png")
                .map(|f| f.data.clone())
                .or_else(|| {
                    extra_previews
                        .get(&(PackageKind::Design, m.id.clone()))
                        .cloned()
                });
            let preview_url = if let Some(png) = preview_data {
                if png.len() > MAX_PREVIEW_PNG_BYTES {
                    return Err(StoreError::Package(format!(
                        "{}: preview.png exceeds {} bytes",
                        m.id, MAX_PREVIEW_PNG_BYTES
                    )));
                }
                let preview_name = format!("design-{}-{}-preview.png", m.id, m.version);
                previews.push((preview_name.clone(), png));
                Some(format!("{base}/{preview_name}"))
            } else {
                None
            };
            items.push(StoreItem::Design(DesignIndexEntry {
                id: m.id,
                name: m.name,
                names: BTreeMap::new(),
                version: m.version,
                author: m.author,
                license: m.license,
                description: BTreeMap::new(),
                targets: m.targets,
                widgets,
                min_app_version,
                preview_url,
                url: format!("{base}/{zip_name}"),
                sha256: sha256_hex(&zip),
                size: zip.len() as u64,
                content_hash: content_hash(&files),
            }));
            zips.push((zip_name, zip));
        }
    }

    items.sort_by(|a, b| (a.kind(), a.id()).cmp(&(b.kind(), b.id())));

    Ok(BuiltIndex {
        index: Index {
            schema: SCHEMA,
            generated_at: opts.generated_at.clone(),
            plugins: plugins_sorted,
            items,
        },
        zips,
        previews,
    })
}

/// Pretty JSON with a trailing newline (the exact bytes that get signed).
pub fn index_to_bytes(index: &Index) -> Vec<u8> {
    let mut v = serde_json::to_vec_pretty(index).expect("index serializes");
    v.push(b'\n');
    v
}

// ---------------------------------------------------------------------------------------------
// Signature + parsing
// ---------------------------------------------------------------------------------------------

/// Verify the minisign signature `sig_text` (contents of `index.json.minisig`) over `bytes`.
/// `pubkey` is the base64 line of a minisign public key (a whole `.pub` file also works).
pub fn verify_signature(pubkey: &str, bytes: &[u8], sig_text: &str) -> Result<(), StoreError> {
    let key_line = pubkey
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("untrusted comment"))
        .unwrap_or("");
    let pk = minisign_verify::PublicKey::from_base64(key_line)
        .map_err(|e| StoreError::Signature(format!("public key: {e}")))?;
    let sig = minisign_verify::Signature::decode(sig_text)
        .map_err(|e| StoreError::Signature(format!("signature: {e}")))?;
    pk.verify(bytes, &sig, false)
        .map_err(|e| StoreError::Signature(e.to_string()))
}

/// Parse the index JSON and check its schema.
pub fn parse_index(bytes: &[u8]) -> Result<Index, StoreError> {
    let idx: Index = serde_json::from_slice(bytes)
        .map_err(|e| StoreError::Index(format!("invalid index: {e}")))?;
    if idx.schema != SCHEMA {
        return Err(StoreError::Index(format!(
            "unsupported index schema {} (this app understands {SCHEMA})",
            idx.schema
        )));
    }
    for p in &idx.plugins {
        if !valid_plugin_id(&p.id) {
            return Err(StoreError::Index(format!("invalid plugin id {:?}", p.id)));
        }
    }
    for item in &idx.items {
        if !valid_package_id(item.id()) {
            return Err(StoreError::Index(format!(
                "invalid {:?} id {:?}",
                item.kind(),
                item.id()
            )));
        }
        parse_version(item.version())?;
    }
    Ok(idx)
}

/// Verify, then parse.
pub fn verify_and_parse(pubkey: &str, bytes: &[u8], sig_text: &str) -> Result<Index, StoreError> {
    verify_signature(pubkey, bytes, sig_text)?;
    parse_index(bytes)
}

/// Version bump rules against the previously published index. Returns one message per violation:
/// a package whose files changed but whose version did not, or whose version went backwards.
pub fn check_version_bumps(previous: &Index, current: &Index) -> Vec<String> {
    let mut errors = Vec::new();
    for cur in &current.plugins {
        let Some(prev) = previous.plugins.iter().find(|p| p.id == cur.id) else {
            continue;
        };
        if cur.version == prev.version {
            if cur.content_hash != prev.content_hash {
                errors.push(format!(
                    "{}: files changed but version is still {} (bump `version` in plugin.toml)",
                    cur.id, cur.version
                ));
            }
        } else if !is_newer(&cur.version, &prev.version) {
            errors.push(format!(
                "{}: version {} is not newer than the published {}",
                cur.id, cur.version, prev.version
            ));
        }
    }
    for cur in &current.items {
        let Some(prev) = previous
            .items
            .iter()
            .find(|p| p.kind() == cur.kind() && p.id() == cur.id())
        else {
            continue;
        };
        let label = match cur.kind() {
            PackageKind::Widget => "widget",
            PackageKind::Design => "design",
            PackageKind::Plugin => "plugin",
        };
        if cur.version() == prev.version() {
            if cur.content_hash() != prev.content_hash() {
                errors.push(format!(
                    "{label} {}: files changed but version is still {} (bump `version`)",
                    cur.id(),
                    cur.version()
                ));
            }
        } else if !is_newer(cur.version(), prev.version()) {
            errors.push(format!(
                "{label} {}: version {} is not newer than the published {}",
                cur.id(),
                cur.version(),
                prev.version()
            ));
        }
    }
    errors
}
