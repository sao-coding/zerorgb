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

/// Fixed modification time of every zip entry (the zip format cannot go below 1980).
const ZIP_MTIME: (u16, u8, u8, u8, u8, u8) = (2020, 1, 1, 0, 0, 0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub schema: u32,
    /// RFC 3339 UTC.
    pub generated_at: String,
    pub plugins: Vec<IndexEntry>,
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
}

/// Build the index and the packages for every `<plugins_dir>/*/plugin.toml`.
pub fn build_index(plugins_dir: &Path, opts: &BuildOptions) -> Result<BuiltIndex, StoreError> {
    parse_version(&opts.default_min_app_version)?;
    let mut dirs: Vec<_> = std::fs::read_dir(plugins_dir)?
        .filter_map(std::result::Result::ok)
        .filter(|e| e.path().join("plugin.toml").is_file())
        .map(|e| e.path())
        .collect();
    dirs.sort();
    let base = opts.base_url.trim_end_matches('/');
    let mut plugins = Vec::new();
    let mut zips = Vec::new();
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
        zips.push((zip_name, zip));
    }
    // Entries and zips are already in sorted directory order; sort by id to be explicit.
    let mut order: Vec<usize> = (0..plugins.len()).collect();
    order.sort_by(|&a, &b| plugins[a].id.cmp(&plugins[b].id));
    let plugins_sorted = order.iter().map(|&i| plugins[i].clone()).collect();
    let zips_sorted = order.iter().map(|&i| zips[i].clone()).collect();
    Ok(BuiltIndex {
        index: Index {
            schema: SCHEMA,
            generated_at: opts.generated_at.clone(),
            plugins: plugins_sorted,
        },
        zips: zips_sorted,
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
    Ok(idx)
}

/// Verify, then parse.
pub fn verify_and_parse(pubkey: &str, bytes: &[u8], sig_text: &str) -> Result<Index, StoreError> {
    verify_signature(pubkey, bytes, sig_text)?;
    parse_index(bytes)
}

/// Version bump rules against the previously published index. Returns one message per violation:
/// a plugin whose files changed but whose version did not, or whose version went backwards.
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
    errors
}
