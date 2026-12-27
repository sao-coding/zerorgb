//! Local media preview reader using daemon-reported `canvases_dir` and `designs_dir`.

use std::path::{Component, Path, PathBuf};
use tauri::State;
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::AppPaths;

use crate::state::AppState;

const MAX_ASSET_BYTES: usize = 32 * 1024 * 1024;
const ALLOWED_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "gif"];

fn is_allowed_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| ALLOWED_EXTENSIONS.contains(&ext.as_str()))
}

fn validate_design_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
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

fn resolve_canvas_asset_path_in(raw: &str, base_dir: &Path) -> Option<PathBuf> {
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

fn resolve_design_asset_path_in(raw: &str, designs_dir: &Path) -> Option<PathBuf> {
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
    if !validate_design_id(design_id_str) {
        return None;
    }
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

fn resolve_managed_asset_path(paths: &AppPaths, raw: &str) -> Option<PathBuf> {
    resolve_canvas_asset_path_in(raw, &paths.canvases_dir)
        .or_else(|| resolve_design_asset_path_in(raw, &paths.designs_dir))
}

fn read_media_preview_in(paths: &AppPaths, raw_path: &str) -> Result<Vec<u8>, ApiError> {
    let resolved =
        resolve_managed_asset_path(paths, raw_path).unwrap_or_else(|| PathBuf::from(raw_path));
    if !is_allowed_ext(&resolved) {
        return Err(ApiError::with_key(
            ErrorCode::InvalidArgument,
            "errors.media.unsupported",
            "unsupported media type (allowed: png, jpg, jpeg, gif)",
        ));
    }
    let meta = std::fs::metadata(&resolved).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.media.missing",
                format!("media file not found: {}", resolved.display()),
            )
            .with_param("detail", resolved.display().to_string())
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
    let bytes = std::fs::read(&resolved).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::with_key(
                ErrorCode::NotFound,
                "errors.media.missing",
                format!("media file not found: {}", resolved.display()),
            )
            .with_param("detail", resolved.display().to_string())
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

#[tauri::command]
pub async fn read_media_preview(
    state: State<'_, AppState>,
    path: String,
) -> Result<tauri::ipc::Response, ApiError> {
    let paths = state.daemon.paths().await?;
    let bytes = tauri::async_runtime::spawn_blocking(move || read_media_preview_in(&paths, &path))
        .await
        .map_err(|e| {
            ApiError::with_key(ErrorCode::Internal, "errors.media.io", e.to_string())
                .with_param("detail", e.to_string())
        })??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_managed_and_local_media_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::with_config_dir(dir.path());

        let asset = paths
            .canvases_dir
            .join("assets")
            .join("picked")
            .join("abc")
            .join("bg.png");
        std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
        std::fs::write(&asset, b"png-bytes").unwrap();

        let design_asset = paths
            .designs_dir
            .join("wide-1")
            .join("assets")
            .join("fg.jpg");
        std::fs::create_dir_all(design_asset.parent().unwrap()).unwrap();
        std::fs::write(&design_asset, b"jpg-bytes").unwrap();

        assert_eq!(
            read_media_preview_in(&paths, "assets/picked/abc/bg.png").unwrap(),
            b"png-bytes"
        );
        assert_eq!(
            read_media_preview_in(&paths, "designs/wide-1/assets/fg.jpg").unwrap(),
            b"jpg-bytes"
        );

        let local = dir.path().join("local.gif");
        std::fs::write(&local, b"gif-bytes").unwrap();
        assert_eq!(
            read_media_preview_in(&paths, &local.to_string_lossy()).unwrap(),
            b"gif-bytes"
        );

        assert!(resolve_managed_asset_path(&paths, "assets/../outside.png").is_none());
        assert!(resolve_managed_asset_path(&paths, "designs/bad id/assets/a.png").is_none());
        assert_eq!(
            read_media_preview_in(&paths, "assets/picked/abc/missing.png")
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.media.missing")
        );
        let txt = dir.path().join("notes.txt");
        std::fs::write(&txt, b"hi").unwrap();
        assert_eq!(
            read_media_preview_in(&paths, &txt.to_string_lossy())
                .unwrap_err()
                .key
                .as_deref(),
            Some("errors.media.unsupported")
        );
    }
}
