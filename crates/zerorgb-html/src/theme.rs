//! HTML theme package (`theme.json`, `theme.html`, `style.css`, `assets/`) and `.zip` import/export.

use crate::error::{HtmlError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// Maximum uncompressed size of an imported `.zip` theme package (20 MB).
pub const MAX_THEME_ZIP_BYTES: u64 = 20 * 1024 * 1024;
/// Maximum number of entries in an imported `.zip`.
pub const MAX_ZIP_ENTRIES: usize = 256;
/// Maximum size of a `data:` URL in templates/CSS (1 MB).
pub const MAX_DATA_URL_BYTES: usize = 1024 * 1024;

const FORBIDDEN_EXTENSIONS: &[&str] = &[
    "exe", "dll", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi",
    "msp", "scr", "com", "pif", "sh", "bash", "zsh", "so", "dylib", "app", "jar", "py", "rb",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ThemeTarget {
    Exact { width: u32, height: u32 },
    Aspect { aspect: String },
}

impl ThemeTarget {
    pub fn matches(&self, width: u32, height: u32, round: bool) -> bool {
        match self {
            Self::Exact {
                width: w,
                height: h,
            } => *w == width && *h == height,
            Self::Aspect { aspect } => match aspect.as_str() {
                "round" => round,
                "square" => !round && width == height,
                "wide" => !round && width > height * 2,
                "portrait" => !round && height > width,
                _ => true,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    Color,
    Sensor,
    Text,
    Bool,
    Number,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeParam {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: ParamType,
    pub default: serde_json::Value,
    #[serde(default)]
    pub label: HashMap<String, String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_version")]
    pub version: String,
    /// Optional target FPS for CSS `@keyframes` animations (defaults to device `max_fps`, capped at 30).
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub targets: Vec<ThemeTarget>,
    #[serde(default)]
    pub params: Vec<ThemeParam>,
}

fn default_version() -> String {
    "1.0.0".to_owned()
}

impl ThemeManifest {
    pub fn default_params_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut map = serde_json::Map::new();
        for p in &self.params {
            map.insert(p.key.clone(), p.default.clone());
        }
        map
    }

    pub fn merged_params(
        &self,
        overrides: &serde_json::Map<String, serde_json::Value>,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut map = self.default_params_map();
        for (k, v) in overrides {
            map.insert(k.clone(), v.clone());
        }
        map
    }
}

/// A loaded HTML theme package on disk (or in-memory for live preview).
#[derive(Debug, Clone)]
pub struct ThemePackage {
    pub manifest: ThemeManifest,
    pub html: String,
    pub css: String,
    pub dir: Option<PathBuf>,
}

/// Validates a theme ID (`[a-zA-Z0-9_-]{1,80}`).
pub fn validate_theme_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(HtmlError::InvalidTheme(format!("invalid theme id '{id}'")));
    }
    Ok(())
}

/// Validates a relative path inside a theme directory (rejects absolute paths, `..`, URLs).
pub fn validate_relative_path(raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HtmlError::UnsafePath("empty path".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("file:")
        || lower.starts_with("data:")
        || lower.starts_with("//")
    {
        return Err(HtmlError::UnsafePath(format!(
            "external or data URL not allowed here: {trimmed}"
        )));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(HtmlError::UnsafePath(format!(
            "absolute path not allowed: {trimmed}"
        )));
    }
    let normalized = trimmed.replace('\\', "/");
    let path = Path::new(&normalized);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains(':') {
                    return Err(HtmlError::UnsafePath(format!(
                        "drive or scheme prefix not allowed: {trimmed}"
                    )));
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(HtmlError::UnsafePath(format!(
                    "path traversal not allowed: {trimmed}"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(HtmlError::UnsafePath(format!("invalid path: {trimmed}")));
    }
    Ok(clean)
}

/// Validates an asset or stylesheet URL (allows `data:` up to 1 MB, rejects `http:`, `https:`, `file:`, `..`, absolute).
pub fn validate_asset_url(raw: &str) -> Result<Option<PathBuf>> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") {
        if trimmed.len() > MAX_DATA_URL_BYTES {
            return Err(HtmlError::UnsafePath(format!(
                "data URL exceeds {MAX_DATA_URL_BYTES} bytes"
            )));
        }
        return Ok(None);
    }
    validate_relative_path(trimmed).map(Some)
}

/// Resolves a relative asset path inside `theme_dir`, ensuring it stays inside `theme_dir`.
pub fn resolve_asset_path(theme_dir: &Path, raw: &str) -> Result<PathBuf> {
    let rel = validate_relative_path(raw)?;
    let joined = theme_dir.join(&rel);
    if let (Ok(canon_root), Ok(canon_target)) = (theme_dir.canonicalize(), joined.canonicalize()) {
        if !canon_target.starts_with(&canon_root) {
            return Err(HtmlError::UnsafePath(format!(
                "asset escapes theme directory: {raw}"
            )));
        }
    }
    Ok(joined)
}

/// Loads a theme package from `<theme_dir>`.
pub fn load_theme(theme_dir: &Path) -> Result<ThemePackage> {
    let json_path = theme_dir.join("theme.json");
    let html_path = theme_dir.join("theme.html");
    if !html_path.is_file() {
        return Err(HtmlError::NotFound(format!(
            "missing theme.html in {}",
            theme_dir.display()
        )));
    }
    let html = fs::read_to_string(&html_path)?;
    let css = fs::read_to_string(theme_dir.join("style.css")).unwrap_or_default();
    let manifest: ThemeManifest = if json_path.is_file() {
        let raw = fs::read_to_string(&json_path)?;
        serde_json::from_str(&raw)
            .map_err(|e| HtmlError::InvalidTheme(format!("invalid theme.json: {e}")))?
    } else {
        let id = theme_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("custom")
            .to_owned();
        ThemeManifest {
            id: id.clone(),
            name: id,
            author: String::new(),
            version: default_version(),
            fps: None,
            targets: Vec::new(),
            params: Vec::new(),
        }
    };
    validate_theme_id(&manifest.id)?;
    Ok(ThemePackage {
        manifest,
        html,
        css,
        dir: Some(theme_dir.to_path_buf()),
    })
}

/// Saves a theme package's core files (`theme.json`, `theme.html`, `style.css`) to `theme_dir`.
pub fn save_theme(theme_dir: &Path, manifest: &ThemeManifest, html: &str, css: &str) -> Result<()> {
    validate_theme_id(&manifest.id)?;
    fs::create_dir_all(theme_dir)?;
    let json = serde_json::to_string_pretty(manifest)
        .map_err(|e| HtmlError::InvalidTheme(format!("serialize theme.json: {e}")))?;
    fs::write(theme_dir.join("theme.json"), json)?;
    fs::write(theme_dir.join("theme.html"), html)?;
    fs::write(theme_dir.join("style.css"), css)?;
    Ok(())
}

fn check_zip_entry_allowed(rel: &Path) -> Result<()> {
    if let Some(ext) = rel.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if FORBIDDEN_EXTENSIONS.contains(&lower.as_str()) {
            return Err(HtmlError::InvalidZip(format!(
                "executable or script file not allowed: {}",
                rel.display()
            )));
        }
    }
    Ok(())
}

/// Imports a `.zip` theme package into `themes_root/<id>/`, returning the loaded `ThemeManifest`.
pub fn import_theme_zip(zip_path: &Path, themes_root: &Path) -> Result<ThemeManifest> {
    let file = fs::File::open(zip_path)?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| HtmlError::InvalidZip(format!("bad zip: {e}")))?;

    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(HtmlError::InvalidZip(format!(
            "too many zip entries (max {MAX_ZIP_ENTRIES})"
        )));
    }

    // Detect optional single top-level wrapper folder (e.g. `my-theme/theme.html`).
    let mut has_root_html = false;
    let mut top_dirs = std::collections::HashSet::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?
            .replace('\\', "/");
        if name == "theme.html" {
            has_root_html = true;
        }
        if let Some(first) = name.split('/').next() {
            if !first.is_empty() {
                top_dirs.insert(first.to_owned());
            }
        }
    }
    let strip_prefix = if !has_root_html && top_dirs.len() == 1 {
        top_dirs.into_iter().next()
    } else {
        None
    };

    let mut total_bytes: u64 = 0;
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut has_html = false;
    let mut manifest_bytes: Option<Vec<u8>> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?
            .replace('\\', "/");
        let trimmed = match &strip_prefix {
            Some(prefix) => raw_name
                .strip_prefix(prefix)
                .and_then(|s| s.strip_prefix('/'))
                .unwrap_or(&raw_name),
            None => &raw_name,
        };
        if trimmed.is_empty() {
            continue;
        }
        let rel = validate_relative_path(trimmed)?;
        check_zip_entry_allowed(&rel)?;

        let declared = entry.size();
        if total_bytes.saturating_add(declared) > MAX_THEME_ZIP_BYTES {
            return Err(HtmlError::InvalidZip(format!(
                "theme exceeds {} MB limit",
                MAX_THEME_ZIP_BYTES / (1024 * 1024)
            )));
        }

        let mut buf = Vec::with_capacity(declared.min(1024 * 1024) as usize);
        let mut limited = (&mut entry).take(MAX_THEME_ZIP_BYTES - total_bytes + 1);
        limited.read_to_end(&mut buf)?;
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > MAX_THEME_ZIP_BYTES {
            return Err(HtmlError::InvalidZip(format!(
                "theme exceeds {} MB limit",
                MAX_THEME_ZIP_BYTES / (1024 * 1024)
            )));
        }

        if rel == Path::new("theme.html") {
            has_html = true;
        } else if rel == Path::new("theme.json") {
            manifest_bytes = Some(buf.clone());
        }
        files.push((rel, buf));
    }

    if !has_html {
        return Err(HtmlError::InvalidZip("missing theme.html in zip".into()));
    }
    let manifest: ThemeManifest = match manifest_bytes {
        Some(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| HtmlError::InvalidZip(format!("invalid theme.json: {e}")))?,
        None => {
            return Err(HtmlError::InvalidZip("missing theme.json in zip".into()));
        }
    };
    validate_theme_id(&manifest.id)?;

    let dest_dir = themes_root.join(&manifest.id);
    fs::create_dir_all(&dest_dir)?;
    for (rel, data) in files {
        let out = dest_dir.join(&rel);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(out, data)?;
    }

    Ok(manifest)
}

/// Exports `theme_dir` to a `.zip` file at `zip_path`.
pub fn export_theme_zip(theme_dir: &Path, zip_path: &Path) -> Result<()> {
    let pkg = load_theme(theme_dir)?;
    let _ = pkg;
    let file = fs::File::create(zip_path)?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    add_dir_to_zip(theme_dir, theme_dir, &mut writer, options)?;
    writer
        .finish()
        .map_err(|e| HtmlError::InvalidZip(format!("finalize zip: {e}")))?;
    Ok(())
}

fn add_dir_to_zip<W: Write + std::io::Seek>(
    root: &Path,
    dir: &Path,
    writer: &mut ZipWriter<W>,
    options: SimpleFileOptions,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            add_dir_to_zip(root, &path, writer, options)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
            let name = rel.to_string_lossy().replace('\\', "/");
            writer
                .start_file(name, options)
                .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
            let bytes = fs::read(&path)?;
            writer.write_all(&bytes)?;
        }
    }
    Ok(())
}
