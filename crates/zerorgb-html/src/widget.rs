//! HTML widget package (`widget.json`, `widget.html`, `style.css`, `assets/`) and `.zip` import/export.

use crate::error::{HtmlError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// Maximum uncompressed size of an imported `.zip` widget package (20 MB).
pub const MAX_WIDGET_ZIP_BYTES: u64 = 20 * 1024 * 1024;
/// Maximum number of entries in an imported `.zip`.
pub const MAX_ZIP_ENTRIES: usize = 256;
/// Maximum size of a `data:` URL in templates/CSS (1 MB).
pub const MAX_DATA_URL_BYTES: usize = 1024 * 1024;

const FORBIDDEN_EXTENSIONS: &[&str] = &[
    "exe", "dll", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi",
    "msp", "scr", "com", "pif", "sh", "bash", "zsh", "so", "dylib", "app", "jar", "py", "rb",
];

/// Pixel size of a widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetSize {
    pub w: u32,
    pub h: u32,
}

impl Default for WidgetSize {
    fn default() -> Self {
        Self { w: 200, h: 200 }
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
pub struct WidgetParam {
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
pub struct WidgetManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_version")]
    pub version: String,
    /// Optional target FPS for CSS `@keyframes` animations (defaults to 15, capped at the device `max_fps` and at 30).
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub license: String,
    /// Size a widget gets when it is added to a design.
    #[serde(default)]
    pub default_size: WidgetSize,
    /// Smallest size the widget stays readable at.
    #[serde(default)]
    pub min_size: Option<WidgetSize>,
    /// Preferred width / height ratio, when the widget only looks right at one shape.
    #[serde(default)]
    pub aspect: Option<f32>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default)]
    pub params: Vec<WidgetParam>,
}

fn default_version() -> String {
    "1.0.0".to_owned()
}

impl WidgetManifest {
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

/// A loaded HTML widget package on disk (or in-memory for live preview).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetPackage {
    pub manifest: WidgetManifest,
    pub html: String,
    pub css: String,
    pub dir: Option<PathBuf>,
}

/// Validates a widget ID (`[a-zA-Z0-9_-]{1,80}`).
pub fn validate_widget_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 80
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(HtmlError::InvalidWidget(format!(
            "invalid widget id '{id}'"
        )));
    }
    Ok(())
}

/// Validates a relative path inside a widget directory (rejects absolute paths, `..`, URLs).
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

/// Resolves a relative asset path inside `widget_dir`, ensuring it stays inside `widget_dir`.
pub fn resolve_asset_path(widget_dir: &Path, raw: &str) -> Result<PathBuf> {
    let rel = validate_relative_path(raw)?;
    let joined = widget_dir.join(&rel);
    if let (Ok(canon_root), Ok(canon_target)) = (widget_dir.canonicalize(), joined.canonicalize()) {
        if !canon_target.starts_with(&canon_root) {
            return Err(HtmlError::UnsafePath(format!(
                "asset escapes widget directory: {raw}"
            )));
        }
    }
    Ok(joined)
}

/// Loads a widget package from `<widget_dir>`.
pub fn load_widget(widget_dir: &Path) -> Result<WidgetPackage> {
    let json_path = widget_dir.join("widget.json");
    let html_path = widget_dir.join("widget.html");
    if !html_path.is_file() {
        return Err(HtmlError::NotFound(format!(
            "missing widget.html in {}",
            widget_dir.display()
        )));
    }
    let html = fs::read_to_string(&html_path)?;
    let css = fs::read_to_string(widget_dir.join("style.css")).unwrap_or_default();
    let manifest: WidgetManifest = if json_path.is_file() {
        let raw = fs::read_to_string(&json_path)?;
        serde_json::from_str(&raw)
            .map_err(|e| HtmlError::InvalidWidget(format!("invalid widget.json: {e}")))?
    } else {
        let id = widget_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("custom")
            .to_owned();
        WidgetManifest {
            id: id.clone(),
            name: id,
            author: String::new(),
            version: default_version(),
            fps: None,
            license: String::new(),
            default_size: WidgetSize::default(),
            min_size: None,
            aspect: None,
            tags: Vec::new(),
            min_app_version: None,
            params: Vec::new(),
        }
    };
    validate_widget_id(&manifest.id)?;
    Ok(WidgetPackage {
        manifest,
        html,
        css,
        dir: Some(widget_dir.to_path_buf()),
    })
}

/// Saves a widget package's core files (`widget.json`, `widget.html`, `style.css`) to `widget_dir`.
pub fn save_widget(
    widget_dir: &Path,
    manifest: &WidgetManifest,
    html: &str,
    css: &str,
) -> Result<()> {
    validate_widget_id(&manifest.id)?;
    fs::create_dir_all(widget_dir)?;
    let json = serde_json::to_string_pretty(manifest)
        .map_err(|e| HtmlError::InvalidWidget(format!("serialize widget.json: {e}")))?;
    fs::write(widget_dir.join("widget.json"), json)?;
    fs::write(widget_dir.join("widget.html"), html)?;
    fs::write(widget_dir.join("style.css"), css)?;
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

/// Imports a `.zip` widget package from `zip_path` into `widgets_root/<id>/`, returning the loaded `WidgetManifest`.
pub fn import_widget_zip(zip_path: &Path, widgets_root: &Path) -> Result<WidgetManifest> {
    let file = fs::File::open(zip_path)?;
    import_widget_zip_reader(file, widgets_root)
}

/// Imports a `.zip` widget package from in-memory bytes into `widgets_root/<id>/`.
pub fn import_widget_zip_bytes(zip_bytes: &[u8], widgets_root: &Path) -> Result<WidgetManifest> {
    import_widget_zip_reader(Cursor::new(zip_bytes), widgets_root)
}

fn import_widget_zip_reader<R: Read + Seek>(
    reader: R,
    widgets_root: &Path,
) -> Result<WidgetManifest> {
    let mut archive =
        ZipArchive::new(reader).map_err(|e| HtmlError::InvalidZip(format!("bad zip: {e}")))?;

    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(HtmlError::InvalidZip(format!(
            "too many zip entries (max {MAX_ZIP_ENTRIES})"
        )));
    }

    // Detect optional single top-level wrapper folder (e.g. `my-widget/widget.html`).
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
        if name == "widget.html" {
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
        if total_bytes.saturating_add(declared) > MAX_WIDGET_ZIP_BYTES {
            return Err(HtmlError::InvalidZip(format!(
                "widget exceeds {} MB limit",
                MAX_WIDGET_ZIP_BYTES / (1024 * 1024)
            )));
        }

        let mut buf = Vec::with_capacity(declared.min(1024 * 1024) as usize);
        let mut limited = (&mut entry).take(MAX_WIDGET_ZIP_BYTES - total_bytes + 1);
        limited.read_to_end(&mut buf)?;
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > MAX_WIDGET_ZIP_BYTES {
            return Err(HtmlError::InvalidZip(format!(
                "widget exceeds {} MB limit",
                MAX_WIDGET_ZIP_BYTES / (1024 * 1024)
            )));
        }

        if rel == Path::new("widget.html") {
            has_html = true;
        } else if rel == Path::new("widget.json") {
            manifest_bytes = Some(buf.clone());
        }
        files.push((rel, buf));
    }

    if !has_html {
        return Err(HtmlError::InvalidZip("missing widget.html in zip".into()));
    }
    let manifest: WidgetManifest = match manifest_bytes {
        Some(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| HtmlError::InvalidZip(format!("invalid widget.json: {e}")))?,
        None => {
            return Err(HtmlError::InvalidZip("missing widget.json in zip".into()));
        }
    };
    validate_widget_id(&manifest.id)?;

    let dest_dir = widgets_root.join(&manifest.id);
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

/// Exports `widget_dir` to a `.zip` file at `zip_path`.
pub fn export_widget_zip(widget_dir: &Path, zip_path: &Path) -> Result<()> {
    let file = fs::File::create(zip_path)?;
    export_widget_zip_writer(widget_dir, file)
}

/// Exports `widget_dir` as in-memory `.zip` bytes.
pub fn export_widget_zip_bytes(widget_dir: &Path) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    export_widget_zip_writer(widget_dir, &mut cursor)?;
    Ok(cursor.into_inner())
}

fn export_widget_zip_writer<W: Write + Seek>(widget_dir: &Path, out: W) -> Result<()> {
    let pkg = load_widget(widget_dir)?;
    let _ = pkg;
    let mut writer = ZipWriter::new(out);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    add_dir_to_zip(widget_dir, widget_dir, &mut writer, options)?;
    writer
        .finish()
        .map_err(|e| HtmlError::InvalidZip(format!("finalize zip: {e}")))?;
    Ok(())
}

/// Exports any [`WidgetPackage`] (on disk or built-in in-memory) to a `.zip` file at `zip_path`.
pub fn export_widget_package(pkg: &WidgetPackage, zip_path: &Path) -> Result<()> {
    if let Some(dir) = pkg.dir.as_deref().filter(|d| d.is_dir()) {
        return export_widget_zip(dir, zip_path);
    }
    let file = fs::File::create(zip_path)?;
    export_widget_package_writer(pkg, file)
}

/// Exports any [`WidgetPackage`] (on disk or built-in in-memory) as in-memory `.zip` bytes.
pub fn export_widget_package_bytes(pkg: &WidgetPackage) -> Result<Vec<u8>> {
    if let Some(dir) = pkg.dir.as_deref().filter(|d| d.is_dir()) {
        return export_widget_zip_bytes(dir);
    }
    let mut cursor = Cursor::new(Vec::new());
    export_widget_package_writer(pkg, &mut cursor)?;
    Ok(cursor.into_inner())
}

fn export_widget_package_writer<W: Write + Seek>(pkg: &WidgetPackage, out: W) -> Result<()> {
    validate_widget_id(&pkg.manifest.id)?;
    let mut writer = ZipWriter::new(out);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let zip_err = |e: zip::result::ZipError| HtmlError::InvalidZip(e.to_string());
    let manifest = serde_json::to_string_pretty(&pkg.manifest)
        .map_err(|e| HtmlError::InvalidWidget(format!("serialize widget.json: {e}")))?;
    for (name, text) in [
        ("widget.json", manifest.as_str()),
        ("widget.html", pkg.html.as_str()),
        ("style.css", pkg.css.as_str()),
    ] {
        writer.start_file(name, options).map_err(zip_err)?;
        writer.write_all(text.as_bytes())?;
    }
    writer.finish().map_err(zip_err)?;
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

/// Writes a shareable design bundle: `design.json`, optional design-level `assets`
/// (`(zip_relative_path, source_file_path)` pairs), plus every widget the design uses under
/// `widgets/<id>/` (manifest, template, stylesheet and assets).
pub fn export_design_bundle_with_assets(
    design_json: &str,
    widgets: &[WidgetPackage],
    assets: &[(String, PathBuf)],
    zip_path: &Path,
) -> Result<()> {
    let file = fs::File::create(zip_path)?;
    export_design_bundle_with_assets_writer(design_json, widgets, assets, file)
}

/// Writes a shareable design bundle with assets into an in-memory `.zip` buffer.
pub fn export_design_bundle_with_assets_bytes(
    design_json: &str,
    widgets: &[WidgetPackage],
    assets: &[(String, PathBuf)],
) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    export_design_bundle_with_assets_writer(design_json, widgets, assets, &mut cursor)?;
    Ok(cursor.into_inner())
}

fn export_design_bundle_with_assets_writer<W: Write + Seek>(
    design_json: &str,
    widgets: &[WidgetPackage],
    assets: &[(String, PathBuf)],
    out: W,
) -> Result<()> {
    let mut writer = ZipWriter::new(out);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let zip_err = |e: zip::result::ZipError| HtmlError::InvalidZip(e.to_string());
    writer.start_file("design.json", options).map_err(zip_err)?;
    writer.write_all(design_json.as_bytes())?;
    for (rel_path, src_path) in assets {
        let clean_rel = validate_relative_path(rel_path)?;
        check_zip_entry_allowed(&clean_rel)?;
        let name = clean_rel.to_string_lossy().replace('\\', "/");
        writer.start_file(name, options).map_err(zip_err)?;
        writer.write_all(&fs::read(src_path)?)?;
    }
    for pkg in widgets {
        validate_widget_id(&pkg.manifest.id)?;
        let base = format!("widgets/{}", pkg.manifest.id);
        let manifest = serde_json::to_string_pretty(&pkg.manifest)
            .map_err(|e| HtmlError::InvalidWidget(format!("serialize widget.json: {e}")))?;
        for (name, text) in [
            ("widget.json", manifest.as_str()),
            ("widget.html", pkg.html.as_str()),
            ("style.css", pkg.css.as_str()),
        ] {
            writer
                .start_file(format!("{base}/{name}"), options)
                .map_err(zip_err)?;
            writer.write_all(text.as_bytes())?;
        }
        let widget_assets = pkg.dir.as_ref().map(|d| d.join("assets"));
        if let Some(assets_dir) = widget_assets.filter(|a| a.is_dir()) {
            add_assets(
                &assets_dir,
                &assets_dir,
                &format!("{base}/assets"),
                &mut writer,
                options,
            )?;
        }
    }
    writer.finish().map_err(zip_err)?;
    Ok(())
}

/// Writes a shareable design bundle: `design.json` plus every widget the design uses under
/// `widgets/<id>/` (manifest, template, stylesheet and assets).
pub fn export_design_bundle(
    design_json: &str,
    widgets: &[WidgetPackage],
    zip_path: &Path,
) -> Result<()> {
    export_design_bundle_with_assets(design_json, widgets, &[], zip_path)
}

/// Writes a shareable design bundle as in-memory `.zip` bytes.
pub fn export_design_bundle_bytes(design_json: &str, widgets: &[WidgetPackage]) -> Result<Vec<u8>> {
    export_design_bundle_with_assets_bytes(design_json, widgets, &[])
}

/// Summary returned after importing a design `.zip` bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedDesign {
    pub id: String,
    pub name: String,
    pub imported_widgets: Vec<String>,
    pub skipped_local_widgets: Vec<String>,
}

/// Kind of package contained in a `.zip` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipPackageKind {
    Widget,
    Design,
}

/// Detects whether a `.zip` file contains a widget package or a design package.
pub fn detect_zip_package_kind(zip_path: &Path) -> Result<ZipPackageKind> {
    let file = fs::File::open(zip_path)?;
    detect_zip_package_kind_reader(file)
}

/// Detects whether in-memory `.zip` bytes contain a widget package or a design package.
pub fn detect_zip_package_kind_bytes(zip_bytes: &[u8]) -> Result<ZipPackageKind> {
    detect_zip_package_kind_reader(Cursor::new(zip_bytes))
}

fn detect_zip_package_kind_reader<R: Read + Seek>(reader: R) -> Result<ZipPackageKind> {
    let mut archive =
        ZipArchive::new(reader).map_err(|e| HtmlError::InvalidZip(format!("bad zip: {e}")))?;
    let mut has_design = false;
    let mut has_widget = false;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?
            .replace('\\', "/");
        let base = name.trim_matches('/');
        if base == "design.json" || base.ends_with("/design.json") && base.matches('/').count() == 1
        {
            has_design = true;
        }
        if base == "widget.html" || base == "widget.json" {
            has_widget = true;
        }
    }
    if has_design {
        Ok(ZipPackageKind::Design)
    } else if has_widget {
        Ok(ZipPackageKind::Widget)
    } else {
        // Fallback: check 1-level nested widget.html / widget.json
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
            let name = entry
                .name()
                .map_err(|e| HtmlError::InvalidZip(e.to_string()))?
                .replace('\\', "/");
            if (name.ends_with("/widget.html") || name.ends_with("/widget.json"))
                && name.matches('/').count() == 1
            {
                return Ok(ZipPackageKind::Widget);
            }
        }
        Err(HtmlError::InvalidZip(
            "zip does not contain design.json or widget.json/widget.html".into(),
        ))
    }
}

/// Normalize a `SavedCanvasDesign` JSON (`layers` in pixels) into a `DesignPackage` JSON
/// (`widgets` in normalized 0..1 coordinates) when importing user-exported design zips.
fn normalize_design_json(bytes: &[u8]) -> Result<(String, String, Vec<u8>)> {
    let mut val: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|e| HtmlError::InvalidZip(format!("invalid design.json: {e}")))?;
    let id = val
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| HtmlError::InvalidZip("design.json missing id".into()))?
        .to_owned();
    validate_widget_id(&id)?;
    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_owned();

    // If exported from SavedCanvasDesign (`layers` + `width` + `height`), normalize into `widgets`.
    if val.get("widgets").is_none() {
        if let Some(layers) = val.get("layers").and_then(|v| v.as_array()).cloned() {
            let width = val
                .get("width")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(320.0)
                .max(1.0);
            let height = val
                .get("height")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(320.0)
                .max(1.0);
            let round = val
                .get("round")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let w_u32 = width.round() as u32;
            let h_u32 = height.round() as u32;
            let mut targets = vec![serde_json::json!({ "width": w_u32, "height": h_u32 })];
            if round {
                targets.push(serde_json::json!({ "aspect": "round" }));
            } else if w_u32 == h_u32 {
                targets.push(serde_json::json!({ "aspect": "square" }));
            } else if w_u32 > h_u32 * 2 {
                targets.push(serde_json::json!({ "aspect": "wide" }));
            } else if h_u32 > w_u32 {
                targets.push(serde_json::json!({ "aspect": "portrait" }));
            }
            let norm_widgets: Vec<serde_json::Value> = layers
                .into_iter()
                .map(|mut l| {
                    let x = l
                        .get("x")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0)
                        / width;
                    let y = l
                        .get("y")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0)
                        / height;
                    let w = l
                        .get("w")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(width)
                        / width;
                    let h = l
                        .get("h")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(height)
                        / height;
                    if let Some(obj) = l.as_object_mut() {
                        obj.remove("id");
                        obj.insert("x".into(), serde_json::json!(x));
                        obj.insert("y".into(), serde_json::json!(y));
                        obj.insert("w".into(), serde_json::json!(w));
                        obj.insert("h".into(), serde_json::json!(h));
                    }
                    l
                })
                .collect();
            let obj = val
                .as_object_mut()
                .ok_or_else(|| HtmlError::InvalidZip("design.json must be a JSON object".into()))?;
            obj.remove("layers");
            obj.remove("width");
            obj.remove("height");
            obj.remove("round");
            obj.remove("updated_at");
            obj.entry("version")
                .or_insert_with(|| serde_json::json!("1.0.0"));
            obj.entry("targets")
                .or_insert_with(|| serde_json::json!(targets));
            obj.insert("widgets".into(), serde_json::json!(norm_widgets));
        } else {
            return Err(HtmlError::InvalidZip(
                "design.json must contain `widgets` or `layers`".into(),
            ));
        }
    }

    let out_bytes = serde_json::to_vec_pretty(&val)
        .map_err(|e| HtmlError::InvalidZip(format!("serialize design.json: {e}")))?;
    Ok((id, name, out_bytes))
}

/// Imports a design `.zip` from `zip_path` into `designs_root/<id>/` and `widgets_root/<wid>/`,
/// never overwriting widgets for which `is_local_widget(wid)` returns true.
pub fn import_design_zip(
    zip_path: &Path,
    designs_root: &Path,
    widgets_root: &Path,
    is_local_widget: impl Fn(&str) -> bool,
) -> Result<ImportedDesign> {
    let file = fs::File::open(zip_path)?;
    import_design_zip_reader(file, designs_root, widgets_root, is_local_widget)
}

/// Imports a design `.zip` from in-memory bytes into `designs_root/<id>/` and `widgets_root/<wid>/`,
/// never overwriting widgets for which `is_local_widget(wid)` returns true.
pub fn import_design_zip_bytes(
    zip_bytes: &[u8],
    designs_root: &Path,
    widgets_root: &Path,
    is_local_widget: impl Fn(&str) -> bool,
) -> Result<ImportedDesign> {
    import_design_zip_reader(
        Cursor::new(zip_bytes),
        designs_root,
        widgets_root,
        is_local_widget,
    )
}

fn import_design_zip_reader<R: Read + Seek>(
    reader: R,
    designs_root: &Path,
    widgets_root: &Path,
    is_local_widget: impl Fn(&str) -> bool,
) -> Result<ImportedDesign> {
    let mut archive =
        ZipArchive::new(reader).map_err(|e| HtmlError::InvalidZip(format!("bad zip: {e}")))?;

    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(HtmlError::InvalidZip(format!(
            "too many zip entries (max {MAX_ZIP_ENTRIES})"
        )));
    }

    let mut has_root_design = false;
    let mut top_dirs = std::collections::HashSet::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| HtmlError::InvalidZip(e.to_string()))?
            .replace('\\', "/");
        if name == "design.json" {
            has_root_design = true;
        }
        if let Some(first) = name.split('/').next() {
            if !first.is_empty() {
                top_dirs.insert(first.to_owned());
            }
        }
    }
    let strip_prefix = if !has_root_design && top_dirs.len() == 1 {
        top_dirs.into_iter().next()
    } else {
        None
    };

    let mut total_bytes: u64 = 0;
    let mut design_files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut widget_files: HashMap<String, Vec<(PathBuf, Vec<u8>)>> = HashMap::new();
    let mut design_json_bytes: Option<Vec<u8>> = None;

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
        if total_bytes.saturating_add(declared) > MAX_WIDGET_ZIP_BYTES {
            return Err(HtmlError::InvalidZip(format!(
                "design exceeds {} MB limit",
                MAX_WIDGET_ZIP_BYTES / (1024 * 1024)
            )));
        }
        let mut buf = Vec::with_capacity(declared.min(1024 * 1024) as usize);
        let mut limited = (&mut entry).take(MAX_WIDGET_ZIP_BYTES - total_bytes + 1);
        limited.read_to_end(&mut buf)?;
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > MAX_WIDGET_ZIP_BYTES {
            return Err(HtmlError::InvalidZip(format!(
                "design exceeds {} MB limit",
                MAX_WIDGET_ZIP_BYTES / (1024 * 1024)
            )));
        }

        let norm_rel = rel.to_string_lossy().replace('\\', "/");
        if norm_rel == "preview.png" && buf.len() > MAX_DATA_URL_BYTES {
            return Err(HtmlError::InvalidZip(
                "preview.png exceeds 1 MB limit".into(),
            ));
        }

        if let Some(rest) = norm_rel.strip_prefix("widgets/") {
            let mut parts = rest.splitn(2, '/');
            let wid = parts.next().unwrap_or("");
            let sub = parts.next().unwrap_or("");
            if !wid.is_empty() && !sub.is_empty() {
                validate_widget_id(wid)?;
                let sub_rel = validate_relative_path(sub)?;
                widget_files
                    .entry(wid.to_owned())
                    .or_default()
                    .push((sub_rel, buf));
            }
        } else if norm_rel == "design.json" {
            design_json_bytes = Some(buf);
        } else {
            design_files.push((rel, buf));
        }
    }

    let raw_design = design_json_bytes
        .ok_or_else(|| HtmlError::InvalidZip("missing design.json in zip".into()))?;
    let (id, name, normalized_json) = normalize_design_json(&raw_design)?;

    let dest_dir = designs_root.join(&id);
    fs::create_dir_all(&dest_dir)?;
    fs::write(dest_dir.join("design.json"), normalized_json)?;
    for (rel, data) in design_files {
        let out = dest_dir.join(&rel);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(out, data)?;
    }

    let mut imported_widgets = Vec::new();
    let mut skipped_local_widgets = Vec::new();
    for (wid, wfiles) in widget_files {
        if !wfiles.iter().any(|(p, _)| p == Path::new("widget.html")) {
            continue;
        }
        if is_local_widget(&wid) {
            skipped_local_widgets.push(wid);
            continue;
        }
        let w_dest = widgets_root.join(&wid);
        fs::create_dir_all(&w_dest)?;
        for (rel, data) in wfiles {
            let out = w_dest.join(&rel);
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(out, data)?;
        }
        imported_widgets.push(wid);
    }
    imported_widgets.sort();
    skipped_local_widgets.sort();

    Ok(ImportedDesign {
        id,
        name,
        imported_widgets,
        skipped_local_widgets,
    })
}

fn add_assets<W: Write + std::io::Seek>(
    root: &Path,
    dir: &Path,
    prefix: &str,
    writer: &mut ZipWriter<W>,
    options: SimpleFileOptions,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            add_assets(root, &path, prefix, writer, options)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
            check_zip_entry_allowed(rel)?;
            let name = format!("{prefix}/{}", rel.to_string_lossy().replace('\\', "/"));
            writer
                .start_file(name, options)
                .map_err(|e| HtmlError::InvalidZip(e.to_string()))?;
            writer.write_all(&fs::read(&path)?)?;
        }
    }
    Ok(())
}
