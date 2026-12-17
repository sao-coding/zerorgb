//! Screen color: a coarse grid of average colors of the primary display. Pure data and math,
//! no IO; the capture side lives in the runtime. Only this grid is ever published: full frames
//! are reduced on the capture side and dropped.

use zerorgb_core::Rgb;

/// Grid columns.
pub const GRID_COLS: usize = 64;
/// Grid rows.
pub const GRID_ROWS: usize = 36;
/// Cells in the grid.
pub const GRID_CELLS: usize = GRID_COLS * GRID_ROWS;

/// Average color of each block of the screen, row-major, row 0 at the top, sRGB. All zero (black)
/// while nothing captures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenGrid {
    pub cells: [[u8; 3]; GRID_CELLS],
}

impl Default for ScreenGrid {
    fn default() -> Self {
        Self {
            cells: [[0; 3]; GRID_CELLS],
        }
    }
}

impl ScreenGrid {
    /// Reduce a BGRA8 image (`stride` bytes per row) to the grid by averaging the pixel block
    /// each cell covers (area average, not point samples). The alpha channel is ignored. An
    /// image smaller than the grid repeats its pixels; an empty or short buffer gives the
    /// all-black grid.
    pub fn from_bgra(src: &[u8], width: usize, height: usize, stride: usize) -> Self {
        let mut grid = Self::default();
        if width == 0
            || height == 0
            || stride < width * 4
            || src.len() < stride * (height - 1) + width * 4
        {
            return grid;
        }
        for cy in 0..GRID_ROWS {
            let y0 = cy * height / GRID_ROWS;
            let y1 = ((cy + 1) * height / GRID_ROWS).max(y0 + 1).min(height);
            for cx in 0..GRID_COLS {
                let x0 = cx * width / GRID_COLS;
                let x1 = ((cx + 1) * width / GRID_COLS).max(x0 + 1).min(width);
                let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
                for y in y0..y1 {
                    let row = &src[y * stride + x0 * 4..y * stride + x1 * 4];
                    for px in row.as_chunks::<4>().0 {
                        b += u64::from(px[0]);
                        g += u64::from(px[1]);
                        r += u64::from(px[2]);
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                grid.cells[cy * GRID_COLS + cx] = [
                    ((r + n / 2) / n) as u8,
                    ((g + n / 2) / n) as u8,
                    ((b + n / 2) / n) as u8,
                ];
            }
        }
        grid
    }

    /// Average color of the screen rectangle `[x0, x1] x [y0, y1]` (normalized 0..=1, x right,
    /// y down). Cells are weighted by how much of them the rectangle covers. A degenerate
    /// rectangle samples the cell containing it.
    pub fn region(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rgb {
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        let (x0, y0, x1, y1) = (fin(x0), fin(y0), fin(x1), fin(y1));
        let (x0, x1) = (x0.min(x1).clamp(0.0, 1.0), x0.max(x1).clamp(0.0, 1.0));
        let (y0, y1) = (y0.min(y1).clamp(0.0, 1.0), y0.max(y1).clamp(0.0, 1.0));
        // Grid space: one cell = 1.0. Widen a degenerate rectangle to one cell.
        let (mut gx0, mut gx1) = (x0 * GRID_COLS as f32, x1 * GRID_COLS as f32);
        let (mut gy0, mut gy1) = (y0 * GRID_ROWS as f32, y1 * GRID_ROWS as f32);
        if gx1 - gx0 < 1e-4 {
            let c = gx0.floor().min(GRID_COLS as f32 - 1.0);
            (gx0, gx1) = (c, c + 1.0);
        }
        if gy1 - gy0 < 1e-4 {
            let c = gy0.floor().min(GRID_ROWS as f32 - 1.0);
            (gy0, gy1) = (c, c + 1.0);
        }
        let (mut r, mut g, mut b, mut w) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (cx0, cx1) = (gx0.floor() as usize, (gx1.ceil() as usize).min(GRID_COLS));
        let (cy0, cy1) = (gy0.floor() as usize, (gy1.ceil() as usize).min(GRID_ROWS));
        for cy in cy0..cy1 {
            let wy = (gy1.min(cy as f32 + 1.0) - gy0.max(cy as f32)).max(0.0);
            for cx in cx0..cx1 {
                let wx = (gx1.min(cx as f32 + 1.0) - gx0.max(cx as f32)).max(0.0);
                let weight = wx * wy;
                let c = self.cells[cy * GRID_COLS + cx];
                r += f32::from(c[0]) * weight;
                g += f32::from(c[1]) * weight;
                b += f32::from(c[2]) * weight;
                w += weight;
            }
        }
        if w <= 0.0 {
            return Rgb::BLACK;
        }
        Rgb::new(
            (r / w).round().clamp(0.0, 255.0) as u8,
            (g / w).round().clamp(0.0, 255.0) as u8,
            (b / w).round().clamp(0.0, 255.0) as u8,
        )
    }

    /// Average color of the whole screen.
    pub fn average(&self) -> Rgb {
        self.region(0.0, 0.0, 1.0, 1.0)
    }
}

/// How deep into the screen (fraction of its size) an edge LED looks.
pub const EDGE_DEPTH: f32 = 0.12;

/// Screen rectangle `[x0, y0, x1, y1]` (normalized) each LED samples. `positions` are the LEDs
/// in index order. Every LED belongs to the screen edge it is nearest to; its rectangle starts
/// at that edge, reaches [`EDGE_DEPTH`] into the screen, and spans the spacing to its nearest
/// neighbour along the edge, centered on the LED.
pub fn led_regions(positions: &[[f32; 2]]) -> Vec<[f32; 4]> {
    let n = positions.len();
    let dist = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    (0..n)
        .map(|i| {
            let p = positions[i];
            let spacing = [i.checked_sub(1), (i + 1 < n).then_some(i + 1)]
                .into_iter()
                .flatten()
                .map(|j| dist(p, positions[j]))
                .filter(|d| *d > 1e-6)
                .fold(f32::INFINITY, f32::min);
            let spacing = if spacing.is_finite() { spacing } else { 0.25 };
            let half = spacing / 2.0;
            let (x, y) = (p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0));
            // Nearest edge: 0 left, 1 right, 2 top, 3 bottom.
            let edge = [x, 1.0 - x, y, 1.0 - y]
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(b.1))
                .map_or(0, |(e, _)| e);
            let (x0, y0, x1, y1) = match edge {
                0 => (0.0, y - half, EDGE_DEPTH, y + half),
                1 => (1.0 - EDGE_DEPTH, y - half, 1.0, y + half),
                2 => (x - half, 0.0, x + half, EDGE_DEPTH),
                _ => (x - half, 1.0 - EDGE_DEPTH, x + half, 1.0),
            };
            [x0.max(0.0), y0.max(0.0), x1.min(1.0), y1.min(1.0)]
        })
        .collect()
}

/// Per-effect rolling average over the last `window` frames of per-LED colors (the screen
/// counterpart of the audio `Smoother`). Window 1 passes colors through.
pub struct ColorSmoother {
    window: usize,
    frames: Vec<Vec<[f32; 3]>>,
    next: usize,
}

impl ColorSmoother {
    /// `window` is clamped to 1..=[`super::MAX_SMOOTHNESS`].
    pub fn new(window: u8) -> Self {
        Self {
            window: usize::from(window).clamp(1, super::MAX_SMOOTHNESS),
            frames: Vec::new(),
            next: 0,
        }
    }

    /// Record `now` and write the average of the recorded frames to `out` (fewer than `window`
    /// right after start; the history restarts when the LED count changes).
    pub fn push(&mut self, now: &[Rgb], out: &mut [Rgb]) {
        let cur: Vec<[f32; 3]> = now
            .iter()
            .map(|c| [f32::from(c.r), f32::from(c.g), f32::from(c.b)])
            .collect();
        if self.frames.first().is_some_and(|f| f.len() != cur.len()) {
            self.frames.clear();
            self.next = 0;
        }
        if self.frames.len() < self.window {
            self.frames.push(cur);
        } else {
            self.frames[self.next] = cur;
        }
        self.next = (self.next + 1) % self.window;
        let k = 1.0 / self.frames.len() as f32;
        for (i, o) in out.iter_mut().enumerate() {
            let mut sum = [0.0f32; 3];
            for f in &self.frames {
                for (s, v) in sum.iter_mut().zip(&f[i]) {
                    *s += v;
                }
            }
            *o = Rgb::new(
                (sum[0] * k).round().clamp(0.0, 255.0) as u8,
                (sum[1] * k).round().clamp(0.0, 255.0) as u8,
                (sum[2] * k).round().clamp(0.0, 255.0) as u8,
            );
        }
    }
}
/// Cinema 21:9 (64:27), as used by ultrawide monitors and most "21:9" films.
const RATIO_21_9: f64 = 64.0 / 27.0;
/// Anamorphic scope, 2.39:1.
const RATIO_SCOPE: f64 = 2.39;

/// Nearest even number (video areas are even-sized), at most `max` rounded down to even.
fn even(v: f64, max: u32) -> u32 {
    let n = ((v / 2.0).round() * 2.0).max(0.0) as u32;
    n.min(max & !1)
}

/// Largest `ratio` (w / h) rectangle centred in the `w` x `h` area at (`x0`, `y0`); sizes are even.
fn centered(x0: u32, y0: u32, w: u32, h: u32, ratio: f64) -> [u32; 4] {
    let (rw, rh) = if f64::from(w) / f64::from(h) > ratio {
        (even(f64::from(h) * ratio, w), h & !1)
    } else {
        (w & !1, even(f64::from(w) / ratio, h))
    };
    [x0 + (w - rw) / 2, y0 + (h - rh) / 2, rw, rh]
}

/// Capture rectangle `[x, y, w, h]` (pixels, even sizes, centred) of a named preset on a monitor
/// of `width` x `height` pixels. `None` for `"full"`, `"custom"` and unknown names (use the
/// stored rectangle, or the whole monitor).
///
/// Presets: `"21:9"`, `"2.39:1"`, `"16:9"`, `"4:3"` (the largest centred area of that ratio) and
/// `"16:9-21:9"` (a 21:9 film letterboxed inside a centred 16:9 picture).
#[must_use]
pub fn region_preset_rect(preset: &str, width: u32, height: u32) -> Option<[u32; 4]> {
    if width < 2 || height < 2 {
        return None;
    }
    match preset {
        "21:9" => Some(centered(0, 0, width, height, RATIO_21_9)),
        "2.39:1" => Some(centered(0, 0, width, height, RATIO_SCOPE)),
        "16:9" => Some(centered(0, 0, width, height, 16.0 / 9.0)),
        "4:3" => Some(centered(0, 0, width, height, 4.0 / 3.0)),
        "16:9-21:9" => {
            let [x, y, w, h] = centered(0, 0, width, height, 16.0 / 9.0);
            Some(centered(x, y, w, h, RATIO_21_9))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Grid whose left half is red and right half blue.
    fn split() -> ScreenGrid {
        let mut g = ScreenGrid::default();
        for y in 0..GRID_ROWS {
            for x in 0..GRID_COLS {
                g.cells[y * GRID_COLS + x] = if x < GRID_COLS / 2 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                };
            }
        }
        g
    }

    #[test]
    fn region_averages_cells_with_partial_coverage() {
        let g = split();
        assert_eq!(g.region(0.0, 0.0, 0.25, 1.0), Rgb::new(255, 0, 0));
        assert_eq!(g.region(0.75, 0.0, 1.0, 1.0), Rgb::new(0, 0, 255));
        // The middle quarter straddles the split evenly.
        assert_eq!(g.region(0.25, 0.0, 0.75, 1.0), Rgb::new(128, 0, 128));
        assert_eq!(g.average(), Rgb::new(128, 0, 128));
        // A rectangle covering one and a half cells weighs them 2:1.
        let mut h = ScreenGrid::default();
        h.cells[0] = [90, 0, 0];
        h.cells[1] = [0, 0, 0];
        let cell = 1.0 / GRID_COLS as f32;
        let row = 1.0 / GRID_ROWS as f32;
        assert_eq!(h.region(0.0, 0.0, 1.5 * cell, row), Rgb::new(60, 0, 0));
    }

    #[test]
    fn degenerate_and_out_of_range_regions_are_safe() {
        let g = split();
        assert_eq!(g.region(0.1, 0.5, 0.1, 0.5), Rgb::new(255, 0, 0));
        assert_eq!(g.region(1.0, 1.0, 1.0, 1.0), Rgb::new(0, 0, 255));
        assert_eq!(g.region(-3.0, -3.0, 9.0, 9.0), g.average());
        assert_eq!(
            g.region(f32::NAN, 0.0, 1.0, 1.0).r,
            g.region(0.0, 0.0, 1.0, 1.0).r
        );
    }

    #[test]
    fn from_bgra_block_averages() {
        // 128x72 image: left half pure red (BGRA 0,0,255,255), right half pure blue.
        let (w, h) = (128, 72);
        let mut img = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let px = &mut img[(y * w + x) * 4..][..4];
                if x < w / 2 {
                    px.copy_from_slice(&[0, 0, 255, 255]);
                } else {
                    px.copy_from_slice(&[255, 0, 0, 255]);
                }
            }
        }
        let g = ScreenGrid::from_bgra(&img, w, h, w * 4);
        assert_eq!(g.cells[0], [255, 0, 0]);
        assert_eq!(g.cells[GRID_COLS - 1], [0, 0, 255]);
        assert_eq!(g.cells[GRID_CELLS - 1], [0, 0, 255]);
        // Block averaging, not point sampling: alternate black / white columns average to gray.
        let mut stripes = vec![0u8; w * h * 4];
        for (i, px) in stripes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = if (i % w) % 2 == 0 { 255 } else { 0 };
            px.copy_from_slice(&[v, v, v, 255]);
        }
        let g = ScreenGrid::from_bgra(&stripes, w, h, w * 4);
        assert!(g.cells.iter().all(|c| c[0] == 128 && c[1] == 128));
    }

    #[test]
    fn from_bgra_handles_padding_and_bad_input() {
        // Stride larger than the row: padding bytes are ignored.
        let (w, h, stride) = (64, 36, 64 * 4 + 16);
        let mut img = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                img[y * stride + x * 4..][..4].copy_from_slice(&[10, 20, 30, 255]);
            }
        }
        let g = ScreenGrid::from_bgra(&img, w, h, stride);
        assert!(g.cells.iter().all(|c| *c == [30, 20, 10]));
        assert_eq!(ScreenGrid::from_bgra(&[], 0, 0, 0), ScreenGrid::default());
        assert_eq!(
            ScreenGrid::from_bgra(&[0; 8], 64, 36, 256),
            ScreenGrid::default()
        );
        // Smaller than the grid: pixels repeat, nothing panics.
        let tiny = ScreenGrid::from_bgra(&[1, 2, 3, 255], 1, 1, 4);
        assert!(tiny.cells.iter().all(|c| *c == [3, 2, 1]));
    }

    #[test]
    fn led_regions_follow_the_nearest_edge() {
        // Three LEDs down the right edge, one along the top.
        let r = led_regions(&[[1.0, 0.8], [1.0, 0.5], [1.0, 0.2], [0.5, 0.0]]);
        // Right edge: x from 1 - depth to 1, y spans the spacing (0.3) around the LED.
        assert!((r[1][0] - (1.0 - EDGE_DEPTH)).abs() < 1e-6 && (r[1][2] - 1.0).abs() < 1e-6);
        assert!((r[1][1] - 0.35).abs() < 1e-6 && (r[1][3] - 0.65).abs() < 1e-6);
        // Top edge: y from 0 to depth.
        assert!(r[3][1].abs() < 1e-6 && (r[3][3] - EDGE_DEPTH).abs() < 1e-6);
        // A single LED still gets a sane rectangle.
        let one = led_regions(&[[0.0, 0.5]]);
        assert!(one[0][0].abs() < 1e-6 && (one[0][2] - EDGE_DEPTH).abs() < 1e-6);
        assert_eq!(led_regions(&[]).len(), 0);
    }

    #[test]
    fn color_smoother_averages_and_resets_on_resize() {
        let mut s = ColorSmoother::new(2);
        let mut out = [Rgb::BLACK; 1];
        s.push(&[Rgb::new(200, 0, 0)], &mut out);
        assert_eq!(out[0], Rgb::new(200, 0, 0));
        s.push(&[Rgb::new(0, 0, 0)], &mut out);
        assert_eq!(out[0], Rgb::new(100, 0, 0));
        s.push(&[Rgb::new(0, 0, 0)], &mut out);
        assert_eq!(out[0], Rgb::BLACK);
        let mut two = [Rgb::BLACK; 2];
        s.push(&[Rgb::new(50, 0, 0), Rgb::new(50, 0, 0)], &mut two);
        assert_eq!(two[0], Rgb::new(50, 0, 0));
        assert_eq!(ColorSmoother::new(0).window, 1);
    }

    #[test]
    fn region_presets_match_the_known_monitor_areas() {
        use super::region_preset_rect as r;
        // 16:9 monitors.
        assert_eq!(r("21:9", 1920, 1080), Some([0, 135, 1920, 810]));
        assert_eq!(r("16:9", 1920, 1080), Some([0, 0, 1920, 1080]));
        assert_eq!(r("4:3", 1920, 1080), Some([240, 0, 1440, 1080]));
        assert_eq!(r("16:9-21:9", 1920, 1080), r("21:9", 1920, 1080));
        assert_eq!(r("21:9", 2560, 1440), Some([0, 180, 2560, 1080]));
        assert_eq!(r("2.39:1", 2560, 1440), Some([0, 184, 2560, 1072]));
        // 21:9 monitor: pillarboxed 16:9 and the film inside it.
        assert_eq!(r("16:9", 3440, 1440), Some([440, 0, 2560, 1440]));
        assert_eq!(r("16:9-21:9", 3440, 1440), Some([440, 180, 2560, 1080]));
        assert_eq!(r("4:3", 3440, 1440), Some([760, 0, 1920, 1440]));
        assert_eq!(r("21:9", 3440, 1440), Some([13, 0, 3414, 1440]));
        // Not presets.
        for p in ["full", "custom", "", "nope"] {
            assert_eq!(r(p, 1920, 1080), None);
        }
        // Everything is even and inside the monitor.
        for (w, h) in [
            (1920, 1080),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
            (1366, 768),
        ] {
            for p in ["21:9", "2.39:1", "16:9", "4:3", "16:9-21:9"] {
                let [x, y, rw, rh] = r(p, w, h).unwrap();
                assert!(rw % 2 == 0 && rh % 2 == 0, "{p} {w}x{h}");
                assert!(x + rw <= w && y + rh <= h, "{p} {w}x{h}");
            }
        }
    }
}
