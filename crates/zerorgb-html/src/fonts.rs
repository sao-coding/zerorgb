//! System font registration and per-widget `@font-face` loading for Takumi.
//!
//! Takumi loads no system fonts on its own; we register the same Windows / Linux / macOS
//! families as `zerorgb-display` once in a `OnceLock` so Parley's per-glyph fallback handles
//! Latin, symbols (`℃`), and CJK text without growing the binary.

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;
use takumi::prelude::{FontResource, FontSource, Fonts};

const SYSTEM_FONT_PATHS: &[&str] = &[
    // Windows: Segoe UI, Bahnschrift, Consolas, Microsoft JhengHei, Microsoft YaHei, SimHei
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\segoeuib.ttf",
    r"C:\Windows\Fonts\bahnschrift.ttf",
    r"C:\Windows\Fonts\consola.ttf",
    r"C:\Windows\Fonts\consolab.ttf",
    r"C:\Windows\Fonts\georgia.ttf",
    r"C:\Windows\Fonts\georgiab.ttf",
    r"C:\Windows\Fonts\msjh.ttc",
    r"C:\Windows\Fonts\msjhbd.ttc",
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\arial.ttf",
    r"C:\Windows\Fonts\arialbd.ttf",
    // Linux
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    // macOS
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/System/Library/Fonts/Menlo.ttc",
    "/System/Library/Fonts/PingFang.ttc",
];

fn base_system_fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut fonts = Fonts::default();
        let matching = ["sans-serif", "sans-serif:lang=zh-tw"]
            .into_iter()
            .filter_map(zerorgb_display::matching_font_file)
            .filter(|p| !SYSTEM_FONT_PATHS.contains(&p.as_str()));
        let known = SYSTEM_FONT_PATHS.iter().map(|p| (*p).to_owned());
        for path in known.chain(matching) {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Err(e) = fonts.register(FontResource::new(bytes)) {
                    tracing::debug!("takumi: skipping system font {path}: {e}");
                }
            }
        }
        fonts
    })
}

/// Returns a `Fonts` instance pre-populated with system fonts.
pub fn system_fonts() -> Fonts {
    base_system_fonts().clone()
}

/// Loads relative `@font-face` URLs reported by `takumi::needs` from `widget_dir`.
pub fn load_widget_fonts<S: std::hash::BuildHasher>(
    fonts: &mut Fonts,
    widget_dir: Option<&Path>,
    urls: impl IntoIterator<Item = String>,
    loaded: &mut HashSet<String, S>,
) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(dir) = widget_dir else {
        return errors;
    };
    for url in urls {
        if loaded.contains(&url) {
            continue;
        }
        match crate::widget::resolve_asset_path(dir, &url) {
            Ok(path) => match std::fs::read(&path) {
                Ok(bytes) => {
                    if let Err(e) = fonts.load_font_file(url.clone(), FontSource::from(bytes)) {
                        errors.push(format!("font '{url}': {e}"));
                    } else {
                        loaded.insert(url);
                    }
                }
                Err(e) => errors.push(format!("font '{url}': {e}")),
            },
            Err(e) => errors.push(e.to_string()),
        }
    }
    errors
}
