//! Safe extraction and atomic replacement of plugin packages; the `installed.json` record.

use crate::error::StoreError;
use crate::index::{
    parse_version, sha256_hex, valid_plugin_id, IndexEntry, ManifestLite, MAX_FILES,
    MAX_UNPACKED_BYTES,
};
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledRecord {
    pub id: String,
    pub version: String,
    /// Always `"store"`.
    pub source: String,
    /// RFC 3339 UTC.
    pub installed_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct InstalledFile {
    #[serde(default)]
    pub plugins: Vec<InstalledRecord>,
}

impl InstalledFile {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        write_atomic(path, &serde_json::to_vec_pretty(self).expect("serializes"))
    }
}

/// Write `bytes` to `path` through a sibling temp file + rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

fn unique_suffix() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{}-{n}", std::process::id())
}

/// Reject entry names that are absolute, escape the folder, or contain odd components.
fn safe_relative(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('\\') || name.contains(':') || name.starts_with('/') {
        return None;
    }
    let p = Path::new(name);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Extract `zip_bytes` into the (new, empty) folder `dest`. Rejects traversal, absolute paths,
/// symlinks, too many / too large files.
pub fn extract_zip(zip_bytes: &[u8], dest: &Path) -> Result<(), StoreError> {
    let mut ar = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
        .map_err(|e| StoreError::Package(format!("not a zip: {e}")))?;
    if ar.len() > MAX_FILES {
        return Err(StoreError::Package("too many files".into()));
    }
    let mut total: u64 = 0;
    for i in 0..ar.len() {
        let mut f = ar
            .by_index(i)
            .map_err(|e| StoreError::Package(e.to_string()))?;
        let name = f
            .name()
            .map(std::borrow::Cow::into_owned)
            .map_err(|_| StoreError::Package("entry name is not valid text".into()))?;
        let rel = safe_relative(&name)
            .ok_or_else(|| StoreError::Package(format!("unsafe path in package: {name:?}")))?;
        let is_link = f.is_symlink() || f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000);
        if is_link {
            return Err(StoreError::Package(format!("symlink in package: {name:?}")));
        }
        let target = dest.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        total = total.saturating_add(f.size());
        if total > MAX_UNPACKED_BYTES {
            return Err(StoreError::Package(
                "package too large when unpacked".into(),
            ));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut data = Vec::new();
        // Never trust the declared size alone.
        (&mut f)
            .take(MAX_UNPACKED_BYTES + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > MAX_UNPACKED_BYTES {
            return Err(StoreError::Package(
                "package too large when unpacked".into(),
            ));
        }
        std::fs::write(&target, data)?;
    }
    Ok(())
}

/// Check `plugin.toml` in `dir` against the index entry.
pub fn validate_extracted(
    dir: &Path,
    entry: &IndexEntry,
    supported_api: &str,
) -> Result<(), StoreError> {
    let text = std::fs::read_to_string(dir.join("plugin.toml"))
        .map_err(|_| StoreError::Package("package has no plugin.toml".into()))?;
    let m = ManifestLite::parse(&text)?;
    if m.id != entry.id {
        return Err(StoreError::Package(format!(
            "plugin.toml id {:?} does not match the index entry {:?}",
            m.id, entry.id
        )));
    }
    if m.version != entry.version {
        return Err(StoreError::Package(format!(
            "plugin.toml version {} does not match the index entry {}",
            m.version, entry.version
        )));
    }
    if m.api != supported_api {
        return Err(StoreError::Incompatible(format!(
            "plugin API {} is not supported (this app speaks API {supported_api})",
            m.api
        )));
    }
    Ok(())
}

/// Verify and install `zip_bytes` for `entry` into `<plugins_dir>/<id>`, replacing any previous
/// copy. `tmp_root` must be on the same volume as `plugins_dir`.
pub fn install_package(
    entry: &IndexEntry,
    zip_bytes: &[u8],
    plugins_dir: &Path,
    tmp_root: &Path,
    supported_api: &str,
) -> Result<(), StoreError> {
    if !valid_plugin_id(&entry.id) {
        return Err(StoreError::Index(format!(
            "invalid plugin id {:?}",
            entry.id
        )));
    }
    parse_version(&entry.version)?;
    if zip_bytes.len() as u64 != entry.size {
        return Err(StoreError::Checksum(format!(
            "size {} does not match the index ({})",
            zip_bytes.len(),
            entry.size
        )));
    }
    let actual = sha256_hex(zip_bytes);
    if !actual.eq_ignore_ascii_case(&entry.sha256) {
        return Err(StoreError::Checksum(format!(
            "sha256 {actual} does not match the index ({})",
            entry.sha256
        )));
    }
    std::fs::create_dir_all(tmp_root)?;
    std::fs::create_dir_all(plugins_dir)?;
    let work = tmp_root.join(format!("{}-{}", entry.id, unique_suffix()));
    let staged = work.join("new");
    let result = (|| {
        std::fs::create_dir_all(&staged)?;
        extract_zip(zip_bytes, &staged)?;
        validate_extracted(&staged, entry, supported_api)?;
        let target = plugins_dir.join(&entry.id);
        let backup = work.join("old");
        let had_old = target.exists();
        if had_old {
            std::fs::rename(&target, &backup)?;
        }
        if let Err(e) = std::fs::rename(&staged, &target) {
            if had_old {
                let _ = std::fs::rename(&backup, &target);
            }
            return Err(StoreError::from(e));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Remove `<plugins_dir>/<id>`; nothing else is ever touched.
pub fn uninstall_package(plugins_dir: &Path, id: &str) -> Result<(), StoreError> {
    if !valid_plugin_id(id) {
        return Err(StoreError::NotFound(id.to_owned()));
    }
    let target = plugins_dir.join(id);
    if !target.is_dir() {
        return Err(StoreError::NotFound(id.to_owned()));
    }
    std::fs::remove_dir_all(&target)?;
    Ok(())
}
