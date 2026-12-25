//! Clean sans-serif text for gauges and panels (`ab_glyph`).
//!
//! The font is loaded once from the system font directory (Segoe UI / Arial on Windows, a few
//! common families elsewhere), so the binary does not grow. When no font file can be found the
//! text falls back to the built-in vector font of [`crate::glyphs`].

use crate::glyphs::{draw_text, text_units, GLYPH_H};
use ab_glyph::{point, Font, FontVec, OutlinedGlyph, PxScale, ScaleFont};
use std::sync::OnceLock;
use tiny_skia::{Color, Pixmap};
use zerorgb_core::display::{FontFamily, TextAlign};

struct Fonts {
    bold: FontVec,
    regular: FontVec,
    condensed: Option<FontVec>,
    mono_bold: Option<FontVec>,
    mono_regular: Option<FontVec>,
    serif_bold: Option<FontVec>,
    serif_regular: Option<FontVec>,
    cjk_bold: Option<FontVec>,
    cjk_regular: Option<FontVec>,
}

const BOLD: &[&str] = &[
    r"C:\Windows\Fonts\segoeuib.ttf",
    r"C:\Windows\Fonts\arialbd.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/Library/Fonts/Arial Bold.ttf",
];
const REGULAR: &[&str] = &[
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\arial.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/Library/Fonts/Arial.ttf",
];
const CJK_BOLD: &[&str] = &[
    r"C:\Windows\Fonts\msjhbd.ttc",
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
    "/System/Library/Fonts/PingFang.ttc",
];
const CJK_REGULAR: &[&str] = &[
    r"C:\Windows\Fonts\msjh.ttc",
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/System/Library/Fonts/PingFang.ttc",
];
const CONDENSED: &[&str] = &[
    r"C:\Windows\Fonts\bahnschrift.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansCondensed-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSansNarrow-Bold.ttf",
];
const MONO_BOLD: &[&str] = &[
    r"C:\Windows\Fonts\consolab.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
    "/System/Library/Fonts/Menlo.ttc",
];
const MONO_REGULAR: &[&str] = &[
    r"C:\Windows\Fonts\consola.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/System/Library/Fonts/Menlo.ttc",
];
const SERIF_BOLD: &[&str] = &[
    r"C:\Windows\Fonts\georgiab.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
    "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
];
const SERIF_REGULAR: &[&str] = &[
    r"C:\Windows\Fonts\georgia.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
    "/System/Library/Fonts/Supplemental/Georgia.ttf",
];

fn load(paths: &[&str]) -> Option<FontVec> {
    paths
        .iter()
        .find_map(|p| FontVec::try_from_vec(std::fs::read(p).ok()?).ok())
}

/// Font file fontconfig picks for `pattern`. Linux distributions keep fonts in different places.
#[cfg(target_os = "linux")]
pub fn matching_font_file(pattern: &str) -> Option<String> {
    // The program of the system, not with the libraries an AppImage points this process at.
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("LD_PRELOAD")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8(out.stdout).ok()?;
    std::path::Path::new(&path).is_file().then_some(path)
}

/// `None`: the fonts of this system are where the lists above look for them.
#[cfg(not(target_os = "linux"))]
pub fn matching_font_file(_pattern: &str) -> Option<String> {
    None
}

fn load_matching(pattern: &str) -> Option<FontVec> {
    load(&[&matching_font_file(pattern)?])
}

fn fonts() -> Option<&'static Fonts> {
    static FONTS: OnceLock<Option<Fonts>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let bold = load(BOLD)
                .or_else(|| load(REGULAR))
                .or_else(|| load_matching("sans-serif:bold"))?;
            let regular = load(REGULAR)
                .or_else(|| load(BOLD))
                .or_else(|| load_matching("sans-serif"))?;
            let condensed = load(CONDENSED);
            let mono_bold = load(MONO_BOLD).or_else(|| load(MONO_REGULAR));
            let mono_regular = load(MONO_REGULAR).or_else(|| load(MONO_BOLD));
            let serif_bold = load(SERIF_BOLD).or_else(|| load(SERIF_REGULAR));
            let serif_regular = load(SERIF_REGULAR).or_else(|| load(SERIF_BOLD));
            let cjk_bold = load(CJK_BOLD)
                .or_else(|| load(CJK_REGULAR))
                .or_else(|| load_matching("sans-serif:bold:lang=zh-tw"));
            let cjk_regular = load(CJK_REGULAR)
                .or_else(|| load(CJK_BOLD))
                .or_else(|| load_matching("sans-serif:lang=zh-tw"));
            Some(Fonts {
                bold,
                regular,
                condensed,
                mono_bold,
                mono_regular,
                serif_bold,
                serif_regular,
                cjk_bold,
                cjk_regular,
            })
        })
        .as_ref()
}

/// Whether a real system font is in use (otherwise the vector fallback draws).
pub fn has_system_font() -> bool {
    fonts().is_some()
}

struct Laid {
    glyphs: Vec<OutlinedGlyph>,
    vectors: Vec<(char, f32)>,
    advance: f32,
    /// Ink bounds `(min_x, min_y, max_x, max_y)` relative to the pen origin on the baseline.
    bounds: (f32, f32, f32, f32),
}

fn layout(
    primary: &FontVec,
    fallback: Option<&FontVec>,
    text: &str,
    px: f32,
    tabular: bool,
) -> Laid {
    let scale = PxScale::from(px.max(1.0));
    let digit_adv = if tabular {
        let s = primary.as_scaled(scale);
        ('0'..='9')
            .map(|d| s.h_advance(primary.glyph_id(d)))
            .fold(0.0f32, f32::max)
    } else {
        0.0
    };
    let mut pen = 0.0f32;
    let mut prev: Option<(&FontVec, ab_glyph::GlyphId)> = None;
    let mut glyphs = Vec::new();
    let mut vectors = Vec::new();
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for c in text.chars() {
        let primary_id = primary.glyph_id(c);
        let resolved = if primary_id.0 != 0 {
            Some((primary, primary_id))
        } else if let Some(fb) = fallback {
            let fb_id = fb.glyph_id(c);
            (fb_id.0 != 0).then_some((fb, fb_id))
        } else {
            None
        };
        let Some((active_font, id)) = resolved else {
            let s = px * 0.72 / GLYPH_H;
            let mut buf = [0u8; 4];
            let cs = c.encode_utf8(&mut buf);
            let vw = text_units(cs) * s;
            vectors.push((c, pen));
            b = (
                b.0.min(pen),
                b.1.min(-GLYPH_H * s),
                b.2.max(pen + vw),
                b.3.max(0.0),
            );
            pen += vw + px * 0.12;
            prev = None;
            continue;
        };
        let scaled = active_font.as_scaled(scale);
        if tabular && c.is_ascii_digit() && std::ptr::eq(active_font, primary) {
            let adv = scaled.h_advance(id);
            let x_off = (digit_adv - adv) / 2.0;
            let g = id.with_scale_and_position(scaled.scale(), point(pen + x_off, 0.0));
            pen += digit_adv;
            prev = None;
            if let Some(o) = active_font.outline_glyph(g) {
                let r = o.px_bounds();
                b = (
                    b.0.min(r.min.x),
                    b.1.min(r.min.y),
                    b.2.max(r.max.x),
                    b.3.max(r.max.y),
                );
                glyphs.push(o);
            }
            continue;
        }
        if let Some((prev_font, prev_id)) = prev {
            if std::ptr::eq(prev_font, active_font)
                && !(tabular && prev_id == primary.glyph_id(':'))
            {
                pen += scaled.kern(prev_id, id);
            }
        }
        let g = id.with_scale_and_position(scaled.scale(), point(pen, 0.0));
        pen += scaled.h_advance(id);
        prev = Some((active_font, id));
        if let Some(o) = active_font.outline_glyph(g) {
            let r = o.px_bounds();
            b = (
                b.0.min(r.min.x),
                b.1.min(r.min.y),
                b.2.max(r.max.x),
                b.3.max(r.max.y),
            );
            glyphs.push(o);
        }
    }
    if glyphs.is_empty() && vectors.is_empty() {
        b = (0.0, 0.0, pen, 0.0);
    }
    Laid {
        glyphs,
        vectors,
        advance: pen,
        bounds: b,
    }
}

fn pick_fonts_family(f: &Fonts, family: FontFamily, bold: bool) -> (&FontVec, Option<&FontVec>) {
    let cjk = if bold {
        f.cjk_bold.as_ref().or(f.cjk_regular.as_ref())
    } else {
        f.cjk_regular.as_ref().or(f.cjk_bold.as_ref())
    };
    let primary = match (family, bold) {
        (FontFamily::Sans, true) => &f.bold,
        (FontFamily::Sans, false) => &f.regular,
        (FontFamily::Condensed, true) => f.condensed.as_ref().unwrap_or(&f.bold),
        (FontFamily::Condensed, false) => f.condensed.as_ref().unwrap_or(&f.regular),
        (FontFamily::Mono, true) => f.mono_bold.as_ref().unwrap_or(&f.bold),
        (FontFamily::Mono, false) => f.mono_regular.as_ref().unwrap_or(&f.regular),
        (FontFamily::Serif, true) => f.serif_bold.as_ref().unwrap_or(&f.bold),
        (FontFamily::Serif, false) => f.serif_regular.as_ref().unwrap_or(&f.regular),
    };
    (primary, cjk)
}

/// Ink width of `text` at font size `px` pixels for a given [`FontFamily`].
pub fn text_width_family(text: &str, px: f32, family: FontFamily, bold: bool) -> f32 {
    match fonts() {
        Some(f) => {
            let (p, fb) = pick_fonts_family(f, family, bold);
            let l = layout(p, fb, text, px, false);
            (l.bounds.2 - l.bounds.0).max(0.0)
        }
        None => text_units(text) * px * 0.7 / GLYPH_H,
    }
}

/// Advance width of `text` with fixed-width (tabular) digits.
#[cfg(test)]
pub fn text_advance_tabular(text: &str, px: f32, family: FontFamily, bold: bool) -> f32 {
    match fonts() {
        Some(f) => {
            let (p, fb) = pick_fonts_family(f, family, bold);
            layout(p, fb, text, px, true).advance
        }
        None => text_units(text) * px * 0.7 / GLYPH_H,
    }
}

/// Largest size `<= px` at which `text` is at most `max_w` pixels wide.
pub fn fit_px(text: &str, px: f32, max_w: f32, bold: bool) -> f32 {
    fit_px_family(text, px, max_w, FontFamily::Sans, bold)
}

/// Largest size `<= px` at which `text` is at most `max_w` pixels wide in `family`.
pub fn fit_px_family(text: &str, px: f32, max_w: f32, family: FontFamily, bold: bool) -> f32 {
    let w = text_width_family(text, px, family, bold);
    if w > max_w && w > 0.0 {
        px * max_w / w
    } else {
        px
    }
}

/// Draw `text` with the ink centered on (`cx`, `cy`), anti-aliased and alpha-blended.
/// `px` is the font size (em height) in pixels.
pub fn draw_text_centered(
    pm: &mut Pixmap,
    text: &str,
    cx: f32,
    cy: f32,
    px: f32,
    color: Color,
    bold: bool,
) {
    draw_text_aligned_family(
        pm,
        text,
        cx,
        cy,
        0.0,
        0.0,
        px,
        color,
        FontFamily::Sans,
        bold,
        TextAlign::Center,
    );
}

/// Draw `text` centered on (`cx`, `cy`) with a specific [`FontFamily`].
#[allow(clippy::too_many_arguments)]
pub fn draw_text_centered_family(
    pm: &mut Pixmap,
    text: &str,
    cx: f32,
    cy: f32,
    px: f32,
    color: Color,
    family: FontFamily,
    bold: bool,
) {
    draw_text_aligned_inner(
        pm,
        text,
        cx,
        cy,
        0.0,
        0.0,
        px,
        color,
        family,
        bold,
        TextAlign::Center,
        false,
    );
}

/// Draw `text` centered on (`cx`, `cy`) with fixed-width (tabular) digits so numbers never shift.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_tabular_centered(
    pm: &mut Pixmap,
    text: &str,
    cx: f32,
    cy: f32,
    px: f32,
    color: Color,
    family: FontFamily,
    bold: bool,
) {
    draw_text_aligned_inner(
        pm,
        text,
        cx,
        cy,
        0.0,
        0.0,
        px,
        color,
        family,
        bold,
        TextAlign::Center,
        true,
    );
}

/// Draw `text` aligned inside `(x, y, w, h)` with fixed-width (tabular) digits.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_tabular_aligned(
    pm: &mut Pixmap,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    px: f32,
    color: Color,
    family: FontFamily,
    bold: bool,
    align: TextAlign,
) {
    draw_text_aligned_inner(pm, text, x, y, w, h, px, color, family, bold, align, true);
}

/// Draw `text` vertically centered inside `(x, y, w, h)` and horizontally aligned per `align`.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_aligned(
    pm: &mut Pixmap,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    px: f32,
    color: Color,
    bold: bool,
    align: TextAlign,
) {
    draw_text_aligned_family(
        pm,
        text,
        x,
        y,
        w,
        h,
        px,
        color,
        FontFamily::Sans,
        bold,
        align,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text_aligned_family(
    pm: &mut Pixmap,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    px: f32,
    color: Color,
    family: FontFamily,
    bold: bool,
    align: TextAlign,
) {
    draw_text_aligned_inner(pm, text, x, y, w, h, px, color, family, bold, align, false);
}

#[allow(clippy::too_many_arguments)]
fn draw_text_aligned_inner(
    pm: &mut Pixmap,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    px: f32,
    color: Color,
    family: FontFamily,
    bold: bool,
    align: TextAlign,
    tabular: bool,
) {
    if text.is_empty() {
        return;
    }
    let cy = y + h / 2.0;
    let Some(f) = fonts() else {
        // Vector fallback: the cap height is about 0.72 em.
        let s = px * 0.72 / GLYPH_H;
        let tw = text_units(text) * s;
        let tx = match align {
            TextAlign::Left => x,
            TextAlign::Center => x + (w - tw) / 2.0,
            TextAlign::Right => x + w - tw,
        };
        draw_text(pm, text, tx, cy - GLYPH_H * s / 2.0, s, color);
        return;
    };
    let (p, fb) = pick_fonts_family(f, family, bold);
    let l = layout(p, fb, text, px, tabular);
    let dx = if tabular {
        match align {
            TextAlign::Left => x,
            TextAlign::Center => (x + w / 2.0) - l.advance / 2.0,
            TextAlign::Right => (x + w) - l.advance,
        }
    } else {
        match align {
            TextAlign::Left => x - l.bounds.0,
            TextAlign::Center => (x + w / 2.0) - f32::midpoint(l.bounds.0, l.bounds.2),
            TextAlign::Right => (x + w) - l.bounds.2,
        }
    };
    let dy = cy - f32::midpoint(l.bounds.1, l.bounds.3);
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let c = color.to_color_u8();
    let ca = f32::from(c.alpha()) / 255.0;
    let data = pm.data_mut();
    for g in &l.glyphs {
        let r = g.px_bounds();
        let (ox, oy) = ((r.min.x + dx).round() as i32, (r.min.y + dy).round() as i32);
        g.draw(|gx, gy, cov| {
            let (px_, py_) = (ox + gx as i32, oy + gy as i32);
            if px_ < 0 || py_ < 0 || px_ >= pw || py_ >= ph {
                return;
            }
            let a = (cov * ca).clamp(0.0, 1.0);
            if a <= 0.0 {
                return;
            }
            let i = (py_ as usize * pw as usize + px_ as usize) * 4;
            let blend =
                |dst: u8, src: u8| (f32::from(src) * a + f32::from(dst) * (1.0 - a)).round() as u8;
            data[i] = blend(data[i], c.red());
            data[i + 1] = blend(data[i + 1], c.green());
            data[i + 2] = blend(data[i + 2], c.blue());
            data[i + 3] = (255.0 * a + f32::from(data[i + 3]) * (1.0 - a)).round() as u8;
        });
    }
    if !l.vectors.is_empty() {
        let s = px * 0.72 / GLYPH_H;
        let vy = dy - GLYPH_H * s;
        let mut buf = [0u8; 4];
        for (c, pen_x) in &l.vectors {
            let cs = c.encode_utf8(&mut buf);
            draw_text(pm, cs, dx + pen_x, vy, s, color);
        }
    }
    let _ = l.advance;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_draws_centered_and_measures() {
        let mut pm = Pixmap::new(300, 100).unwrap();
        draw_text_centered(&mut pm, "67℃", 150.0, 50.0, 60.0, Color::WHITE, true);
        let d = pm.data();
        let (mut x0, mut x1, mut y0, mut y1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for y in 0..100 {
            for x in 0..300 {
                if d[(y * 300 + x) * 4 + 3] > 0 {
                    x0 = x0.min(x as i32);
                    x1 = x1.max(x as i32);
                    y0 = y0.min(y as i32);
                    y1 = y1.max(y as i32);
                }
            }
        }
        assert!(x1 > x0 && y1 > y0, "something is drawn");
        assert!(
            (x0 + x1 - 300).abs() <= 4,
            "horizontally centered: {x0}..{x1}"
        );
        assert!(
            (y0 + y1 - 100).abs() <= 4,
            "vertically centered: {y0}..{y1}"
        );
        assert!(
            text_width_family("980", 40.0, FontFamily::Sans, true)
                > text_width_family("9", 40.0, FontFamily::Sans, true)
        );
        assert!(fit_px("CPU TEMPERATURE", 80.0, 100.0, true) < 80.0);
    }

    #[test]
    fn celsius_glyph_renders_and_is_not_notdef() {
        let mut cel = Pixmap::new(100, 100).unwrap();
        let mut notdef = Pixmap::new(100, 100).unwrap();
        draw_text_centered(&mut cel, "℃", 50.0, 50.0, 48.0, Color::WHITE, true);
        draw_text_centered(
            &mut notdef,
            "\u{E000}",
            50.0,
            50.0,
            48.0,
            Color::WHITE,
            true,
        );
        assert!(cel.data().iter().skip(3).step_by(4).any(|&a| a > 0));
        assert_ne!(cel.data(), notdef.data(), "℃ must not render as .notdef");
    }

    #[test]
    fn mixed_cjk_and_celsius_renders_without_notdef() {
        let text = "CPU 溫度 67℃";
        let mut pm = Pixmap::new(280, 80).unwrap();
        draw_text_centered(&mut pm, text, 140.0, 40.0, 28.0, Color::WHITE, true);
        assert!(pm.data().iter().skip(3).step_by(4).any(|&a| a > 0));
        if let Some(f) = fonts() {
            let (p, fb) = pick_fonts_family(f, FontFamily::Sans, true);
            for ch in text.chars() {
                let ok = p.glyph_id(ch).0 != 0 || fb.is_some_and(|cjk| cjk.glyph_id(ch).0 != 0);
                assert!(ok, "missing glyph for {ch:?}");
            }
        }
    }

    #[test]
    fn tabular_digits_have_fixed_advance_and_center() {
        let w_clock_1 = text_advance_tabular("11:11:11", 48.0, FontFamily::Sans, true);
        let w_clock_0 = text_advance_tabular("00:00:00", 48.0, FontFamily::Sans, true);
        assert!(
            (w_clock_1 - w_clock_0).abs() <= 2.0,
            "clock tabular advance mismatch: {w_clock_1} vs {w_clock_0}"
        );

        let w_val_1 = text_advance_tabular("11", 48.0, FontFamily::Sans, true);
        let w_val_8 = text_advance_tabular("88", 48.0, FontFamily::Sans, true);
        assert!(
            (w_val_1 - w_val_8).abs() <= 2.0,
            "value tabular advance mismatch: {w_val_1} vs {w_val_8}"
        );

        let center_x = |s: &str| -> f32 {
            let mut pm = Pixmap::new(300, 100).unwrap();
            draw_text_tabular_centered(
                &mut pm,
                s,
                150.0,
                50.0,
                48.0,
                Color::WHITE,
                FontFamily::Sans,
                true,
            );
            let d = pm.data();
            let (mut x0, mut x1) = (300i32, 0i32);
            for y in 0..100 {
                for x in 0..300 {
                    if d[(y * 300 + x) * 4 + 3] > 0 {
                        x0 = x0.min(x as i32);
                        x1 = x1.max(x as i32);
                    }
                }
            }
            (x0 + x1) as f32 / 2.0
        };
        assert!((center_x("11:11:11") - center_x("00:00:00")).abs() <= 2.0);
        assert!((center_x("11") - center_x("88")).abs() <= 2.0);
    }
}
