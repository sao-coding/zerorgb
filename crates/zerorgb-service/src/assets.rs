//! Server-managed media asset storage, path resolution, and import-time reference validation.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::display::{CanvasLayerKind, DisplayMode};
use zerorgb_core::AppPaths;

/// Maximum media asset size accepted on import or HTTP validation (32 MiB).
pub const MAX_ASSET_BYTES: usize = 32 * 1024 * 1024;
const ALLOWED_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "gif"];

/// Metadata returned when a media asset is imported into managed storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedAsset {
    pub id: String,
    #[serde(rename = "ref")]
    pub asset_ref: String,
    pub mime: String,
    pub size: usize,
}

/// Sanitize an asset filename to ASCII `[a-zA-Z0-9._-]`, defaulting to `image.png`.
pub fn sanitize_asset_filename(name: &str) -> String {
    let raw = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("image.png");
    let sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        "image.png".into()
    } else {
        sanitized
    }
}

fn is_allowed_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| ALLOWED_EXTENSIONS.contains(&ext.as_str()))
}

fn check_contained(root: &Path, candidate: &Path) -> bool {
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return true;
    };
    if let Ok(canon_target) = std::fs::canonicalize(candidate) {
        return canon_target.starts_with(&canon_root);
    }
    if let Some(parent) = candidate.parent() {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            return canon_parent.starts_with(&canon_root);
        }
    }
    true
}

/// Resolve a relative `"assets/..."` canvas asset reference inside `base_dir` (e.g. `canvases_dir`),
/// rejecting absolute paths, drive prefixes, and `..` components.
pub fn resolve_canvas_asset_path_in(raw: &str, base_dir: &Path) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return None;
    }
    let mut comps = rel.components();
    if !matches!(comps.next(), Some(Component::Normal(c)) if c == "assets") {
        return None;
    }
    if comps.any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let joined = base_dir.join(rel);
    check_contained(&base_dir.join("assets"), &joined).then_some(joined)
}

/// Resolve a relative `"designs/<id>/assets/..."` reference inside `designs_dir`.
pub fn resolve_design_asset_path_in(raw: &str, designs_dir: &Path) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return None;
    }
    let mut comps = rel.components();
    if !matches!(comps.next(), Some(Component::Normal(c)) if c == "designs") {
        return None;
    }
    let Some(Component::Normal(design_id)) = comps.next() else {
        return None;
    };
    let design_id_str = design_id.to_str()?;
    zerorgb_html::validate_widget_id(design_id_str).ok()?;
    if !matches!(comps.next(), Some(Component::Normal(c)) if c == "assets") {
        return None;
    }
    let rest: PathBuf = comps
        .map(|c| match c {
            Component::Normal(p) => Some(p),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .collect();
    if rest.as_os_str().is_empty() {
        return None;
    }
    let joined = designs_dir.join(design_id_str).join("assets").join(rest);
    check_contained(designs_dir, &joined).then_some(joined)
}

/// Resolve a server-managed asset reference (`"assets/..."` or `"designs/<id>/assets/..."`)
/// against [`AppPaths`].
pub fn resolve_managed_asset_path(paths: &AppPaths, raw: &str) -> Option<PathBuf> {
    resolve_canvas_asset_path_in(raw, &paths.canvases_dir)
        .or_else(|| resolve_design_asset_path_in(raw, &paths.designs_dir))
}

/// Resolve a managed asset ref when valid, otherwise pass through `raw` as a local path.
pub fn resolve_asset_str(paths: &AppPaths, raw: &str) -> PathBuf {
    resolve_managed_asset_path(paths, raw).unwrap_or_else(|| PathBuf::from(raw.trim()))
}

/// Rewrite managed asset refs inside [`DisplayMode::Canvas`] into resolved filesystem paths
/// before handing the mode to `zerorgb-runtime` / `zerorgb-display`.
pub fn resolve_mode_asset_paths(paths: &AppPaths, mode: &mut DisplayMode) {
    if let DisplayMode::Canvas {
        background, layers, ..
    } = mode
    {
        if let Some(bg) = background.as_mut() {
            if let Some(p) = resolve_managed_asset_path(paths, bg) {
                *bg = p.to_string_lossy().into_owned();
            }
        }
        for layer in layers {
            if let CanvasLayerKind::Image { path, .. } = &mut layer.kind {
                if let Some(p) = resolve_managed_asset_path(paths, path) {
                    *path = p.to_string_lossy().into_owned();
                }
            }
        }
    }
}

/// Import image bytes into `<canvases_dir>/assets/picked/<sha256_12>/<sanitized_filename>`.
pub fn import_canvas_asset_bytes(
    paths: &AppPaths,
    filename: &str,
    bytes: &[u8],
) -> Result<ImportedAsset, ApiError> {
    if bytes.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "image asset is empty",
        ));
    }
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "image asset exceeds 32 MiB",
        ));
    }
    let clean_name = sanitize_asset_filename(filename);
    if !is_allowed_ext(Path::new(&clean_name)) {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "unsupported image format",
        ));
    }
    let mime = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::Gif) => "image/gif",
        _ => {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "unsupported image format",
            ))
        }
    };

    let digest = Sha256::digest(bytes);
    let mut hash12 = String::with_capacity(12);
    for b in &digest[..6] {
        let _ = write!(hash12, "{b:02x}");
    }
    let id = format!("picked/{hash12}/{clean_name}");
    let asset_ref = format!("assets/{id}");
    let dest = paths.canvases_dir.join(&asset_ref);
    if !dest.is_file() {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
        }
        std::fs::write(&dest, bytes)
            .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    }
    Ok(ImportedAsset {
        id,
        asset_ref,
        mime: mime.to_owned(),
        size: bytes.len(),
    })
}

/// Import a local image file from `source` into `<canvases_dir>/assets/picked/...` (used by
/// desktop and local CLI; returns the relative `"assets/..."` reference).
pub fn import_canvas_asset_from_path(paths: &AppPaths, source: &str) -> Result<String, ApiError> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "missing image path",
        ));
    }
    if resolve_canvas_asset_path_in(trimmed, &paths.canvases_dir).is_some_and(|p| p.is_file()) {
        return Ok(trimmed.replace('\\', "/"));
    }
    let src = Path::new(trimmed);
    if !is_allowed_ext(src) {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "unsupported image format",
        ));
    }
    let meta = std::fs::metadata(src)
        .map_err(|e| ApiError::new(ErrorCode::NotFound, format!("asset missing: {e}")))?;
    if !meta.is_file() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "asset path is not a file",
        ));
    }
    if meta.len() > MAX_ASSET_BYTES as u64 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "image asset exceeds 32 MiB",
        ));
    }
    let bytes =
        std::fs::read(src).map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.png");
    let imported = import_canvas_asset_bytes(paths, name, &bytes)?;
    Ok(imported.asset_ref)
}

/// Validate that `raw` is either empty or an existing server-managed image asset (`<= 32 MiB`).
pub fn validate_managed_asset_ref(paths: &AppPaths, raw: &str) -> Result<(), ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let Some(resolved) = resolve_managed_asset_path(paths, trimmed) else {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!("media path must be a managed asset reference: {trimmed}"),
        ));
    };
    if !is_allowed_ext(&resolved) {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "unsupported media type (allowed: png, jpg, jpeg, gif)",
        ));
    }
    let meta = std::fs::metadata(&resolved).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            ApiError::new(ErrorCode::NotFound, format!("asset not found: {trimmed}"))
        }
        _ => ApiError::new(
            ErrorCode::InvalidArgument,
            format!("asset not readable: {e}"),
        ),
    })?;
    if !meta.is_file() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "asset path is not a file",
        ));
    }
    if meta.len() > MAX_ASSET_BYTES as u64 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "asset exceeds 32 MiB",
        ));
    }
    Ok(())
}

/// Validate that every media reference in a [`DisplayMode`] points to a valid server-managed asset.
pub fn validate_display_mode_refs(paths: &AppPaths, mode: &DisplayMode) -> Result<(), ApiError> {
    match mode {
        DisplayMode::Media { path, .. } => validate_managed_asset_ref(paths, path),
        DisplayMode::Gauge {
            background: Some(p),
            ..
        }
        | DisplayMode::Panel {
            background: Some(p),
            ..
        } => validate_managed_asset_ref(paths, p),
        DisplayMode::Canvas {
            background, layers, ..
        } => {
            if let Some(bg) = background.as_deref() {
                validate_managed_asset_ref(paths, bg)?;
            }
            for layer in layers {
                if let CanvasLayerKind::Image { path, .. } = &layer.kind {
                    validate_managed_asset_ref(paths, path)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_ref_in_json(
    paths: &AppPaths,
    raw: &str,
    allow_bundle_assets: bool,
) -> Result<(), ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if allow_bundle_assets {
        let normalized = trimmed.replace('\\', "/");
        if let Ok(rel) = zerorgb_html::validate_relative_path(&normalized) {
            if matches!(
                rel.components().next(),
                Some(Component::Normal(c)) if c == "assets"
            ) {
                return Ok(());
            }
        }
    }
    validate_managed_asset_ref(paths, trimmed)
}

fn read_media_file(path: &Path) -> Result<Vec<u8>, ApiError> {
    if !is_allowed_ext(path) {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.unsupported",
            "unsupported media type (allowed: png, jpg, jpeg, gif)",
        ));
    }
    let meta = std::fs::metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.media.missing",
                format!("media file not found: {}", path.display()),
            )
            .with_param("detail", path.display().to_string())
        } else {
            ApiError::with_key(ErrorCode::Internal, "errors.media.io", e.to_string())
                .with_param("detail", e.to_string())
        }
    })?;
    if !meta.is_file() {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.notFile",
            "media path is not a file",
        ));
    }
    if meta.len() > MAX_ASSET_BYTES as u64 {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.tooLarge",
            "media file exceeds 32 MiB",
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.media.missing",
                format!("media file not found: {}", path.display()),
            )
            .with_param("detail", path.display().to_string())
        } else {
            ApiError::with_key(ErrorCode::Internal, "errors.media.io", e.to_string())
                .with_param("detail", e.to_string())
        }
    })?;
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.tooLarge",
            "media file exceeds 32 MiB",
        ));
    }
    Ok(bytes)
}

/// Read raw bytes of a local or server-managed media file (`png`, `jpg`, `jpeg`, `gif`, `<= 32 MiB`)
/// for desktop preview.
pub fn read_media_preview(paths: &AppPaths, raw_path: &str) -> Result<Vec<u8>, ApiError> {
    let resolved =
        resolve_managed_asset_path(paths, raw_path).unwrap_or_else(|| PathBuf::from(raw_path));
    read_media_file(&resolved)
}

/// Read raw bytes of a server-managed asset reference (`assets/...` or `designs/<id>/assets/...`).
pub fn read_managed_asset_bytes(paths: &AppPaths, asset_ref: &str) -> Result<Vec<u8>, ApiError> {
    let Some(resolved) = resolve_managed_asset_path(paths, asset_ref) else {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.unsupported",
            format!("media path must be a managed asset reference: {asset_ref}"),
        ));
    };
    read_media_file(&resolved)
}

/// Delete a server-managed asset under `canvases/assets/` by relative asset id
/// (e.g. `picked/<hash12>/<filename>` or `<canvas_id>/<filename>`). Does not run GC.
pub fn delete_managed_asset(paths: &AppPaths, id: &str) -> Result<(), ApiError> {
    let trimmed = id.trim().trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.contains(':')
    {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.unsupported",
            format!("invalid managed asset id: {id}"),
        ));
    }
    let candidate = format!("assets/{trimmed}");
    let Some(resolved) = resolve_canvas_asset_path_in(&candidate, &paths.canvases_dir) else {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.unsupported",
            format!("invalid managed asset id: {id}"),
        ));
    };
    let meta = std::fs::symlink_metadata(&resolved).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.media.missing",
                format!("asset not found: {trimmed}"),
            )
            .with_param("detail", trimmed.to_owned())
        } else {
            ApiError::with_key(ErrorCode::Internal, "errors.media.io", e.to_string())
                .with_param("detail", e.to_string())
        }
    })?;
    if !meta.is_file() {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.notFile",
            "asset path is not a file",
        ));
    }
    std::fs::remove_file(&resolved).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.media.missing",
                format!("asset not found: {trimmed}"),
            )
            .with_param("detail", trimmed.to_owned())
        } else {
            ApiError::with_key(ErrorCode::Internal, "errors.media.io", e.to_string())
                .with_param("detail", e.to_string())
        }
    })
}

/// Validate media path references inside a `design.json` or `SavedCanvasDesign` JSON value.
/// When `allow_bundle_assets` is true (zip imports), relative `"assets/..."` refs are permitted
/// alongside existing server-managed refs; otherwise only existing managed refs are permitted.
pub fn validate_design_json_refs(
    paths: &AppPaths,
    val: &serde_json::Value,
    allow_bundle_assets: bool,
) -> Result<(), ApiError> {
    if let Some(bg) = val.get("background").and_then(|v| v.as_str()) {
        validate_ref_in_json(paths, bg, allow_bundle_assets)?;
    }
    for key in ["widgets", "layers"] {
        if let Some(items) = val.get(key).and_then(|v| v.as_array()) {
            for item in items {
                if let Some(kind) = item.get("kind").and_then(|v| v.as_object()) {
                    if kind.get("type").and_then(|v| v.as_str()) == Some("image") {
                        if let Some(p) = kind.get("path").and_then(|v| v.as_str()) {
                            validate_ref_in_json(paths, p, allow_bundle_assets)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png_bytes() -> Vec<u8> {
        let raw = zerorgb_html::RgbaImage::new(16, 16);
        zerorgb_html::encode_rgba_png(&raw).unwrap()
    }

    #[test]
    fn picked_asset_copies_into_canvases_assets_without_source_path() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let src_dir = dir.path().join("scratch");
        std::fs::create_dir_all(&src_dir).unwrap();

        let src_img = src_dir.join("emblem.png");
        std::fs::write(&src_img, sample_png_bytes()).unwrap();

        let rel = import_canvas_asset_from_path(&paths, &src_img.to_string_lossy()).unwrap();
        assert!(rel.starts_with("assets/picked/"));
        assert!(rel.ends_with("/emblem.png"));
        assert!(!rel.contains("scratch"));

        let resolved = resolve_canvas_asset_path_in(&rel, &paths.canvases_dir).unwrap();
        assert!(resolved.is_file());
        assert!(
            resolve_canvas_asset_path_in("assets/../secret.png", &paths.canvases_dir).is_none()
        );
    }

    #[test]
    fn import_canvas_asset_bytes_validates_format_and_size() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());

        let png = sample_png_bytes();
        let imported = import_canvas_asset_bytes(&paths, "../weird name?.png", &png).unwrap();
        assert!(imported.asset_ref.starts_with("assets/picked/"));
        assert!(imported.asset_ref.ends_with("/weird_name_.png"));
        assert_eq!(imported.mime, "image/png");
        assert_eq!(imported.size, png.len());
        assert!(resolve_managed_asset_path(&paths, &imported.asset_ref)
            .unwrap()
            .is_file());

        // Rejects invalid image payload masquerading as PNG
        assert!(import_canvas_asset_bytes(&paths, "fake.png", b"not-a-png").is_err());
        // Rejects unsupported extension even with PNG bytes
        assert!(import_canvas_asset_bytes(&paths, "script.svg", &png).is_err());
        // Rejects empty bytes
        assert!(import_canvas_asset_bytes(&paths, "empty.png", &[]).is_err());
    }

    #[test]
    fn resolve_design_and_canvas_asset_paths_reject_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());

        let design_asset = paths
            .designs_dir
            .join("wide-dashboard")
            .join("assets")
            .join("bg.png");
        std::fs::create_dir_all(design_asset.parent().unwrap()).unwrap();
        std::fs::write(&design_asset, sample_png_bytes()).unwrap();

        let resolved =
            resolve_managed_asset_path(&paths, "designs/wide-dashboard/assets/bg.png").unwrap();
        assert_eq!(resolved, design_asset);

        for bad in [
            "",
            "C:\\Windows\\System32\\a.png",
            "/etc/passwd",
            "assets/../outside.png",
            "designs/../outside.png",
            "designs/bad id/assets/bg.png",
            "designs/wide-dashboard/widget.html",
            "http://example.com/a.png",
        ] {
            assert!(
                resolve_managed_asset_path(&paths, bad).is_none(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn validate_display_mode_and_design_json_refs_enforces_managed_assets() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let imported = import_canvas_asset_bytes(&paths, "bg.png", &sample_png_bytes()).unwrap();

        let good_mode = DisplayMode::Canvas {
            background_color: zerorgb_core::Rgb::BLACK,
            background: Some(imported.asset_ref.clone()),
            layers: vec![],
        };
        assert!(validate_display_mode_refs(&paths, &good_mode).is_ok());

        let bad_mode = DisplayMode::Canvas {
            background_color: zerorgb_core::Rgb::BLACK,
            background: Some("C:/evil/bg.png".into()),
            layers: vec![],
        };
        assert!(validate_display_mode_refs(&paths, &bad_mode).is_err());

        let zip_design = serde_json::json!({
            "id": "d1",
            "background": "assets/bg.png",
            "widgets": [
                { "kind": { "type": "image", "path": "assets/fg.png" } }
            ]
        });
        assert!(validate_design_json_refs(&paths, &zip_design, true).is_ok());
        assert!(validate_design_json_refs(&paths, &zip_design, false).is_err());

        let evil_zip_design = serde_json::json!({
            "id": "d1",
            "background": "/etc/passwd",
            "widgets": []
        });
        assert!(validate_design_json_refs(&paths, &evil_zip_design, true).is_err());
    }

    #[test]
    fn read_media_preview_and_managed_asset_bytes_return_localized_errors() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let png = sample_png_bytes();
        let imported = import_canvas_asset_bytes(&paths, "bg.png", &png).unwrap();

        assert_eq!(
            read_media_preview(&paths, &imported.asset_ref).unwrap(),
            png
        );
        assert_eq!(
            read_managed_asset_bytes(&paths, &imported.asset_ref).unwrap(),
            png
        );

        let local_png = dir.path().join("local.png");
        std::fs::write(&local_png, &png).unwrap();
        let local_str = local_png.to_string_lossy().into_owned();
        assert_eq!(read_media_preview(&paths, &local_str).unwrap(), png);
        assert_eq!(
            read_managed_asset_bytes(&paths, &local_str)
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.media.unsupported")
        );

        let missing_err =
            read_media_preview(&paths, "assets/picked/000000000000/nope.png").unwrap_err();
        assert_eq!(missing_err.code, ErrorCode::NotFound);
        assert_eq!(missing_err.key.as_deref(), Some("errors.media.missing"));

        let txt = dir.path().join("notes.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert_eq!(
            read_media_preview(&paths, &txt.to_string_lossy())
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.media.unsupported")
        );

        let subdir_png = dir.path().join("folder.png");
        std::fs::create_dir_all(&subdir_png).unwrap();
        assert_eq!(
            read_media_preview(&paths, &subdir_png.to_string_lossy())
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.media.notFile")
        );
    }

    #[test]
    fn delete_managed_asset_removes_file_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());
        let imported = import_canvas_asset_bytes(&paths, "bg.png", &sample_png_bytes()).unwrap();
        let disk_path = resolve_managed_asset_path(&paths, &imported.asset_ref).unwrap();
        assert!(disk_path.is_file());

        delete_managed_asset(&paths, &imported.id).unwrap();
        assert!(!disk_path.exists());

        let missing = delete_managed_asset(&paths, &imported.id).unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);

        for bad in ["", "/", "../secret.png", "picked/../../x.png", "C:\\x.png"] {
            let err = delete_managed_asset(&paths, bad).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad:?}");
        }
    }
}
