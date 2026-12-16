//! Maps a zone's LEDs onto the virtual `width x height` matrix an effect draws on.
//!
//! * a matrix zone is used as is;
//! * a zone with per-LED `positions` becomes a sparse matrix: perimeter strips (monitor
//!   backlights) are laid out as the frame of a grid, anything else is rasterised;
//! * any other zone is a `n x 1` row.
//!
//! The effect writes the whole grid; each LED reads the cell it is mapped to.

/// How far from a screen edge an LED may sit and still count as part of the perimeter.
const EDGE_TOLERANCE: f32 = 0.2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub width: usize,
    pub height: usize,
    /// Per LED: index into the `width * height` grid (row-major).
    pub cells: Vec<usize>,
}

impl Layout {
    pub fn linear(n: usize) -> Self {
        Self {
            width: n.max(1),
            height: 1,
            cells: (0..n).collect(),
        }
    }

    pub fn matrix(w: usize, h: usize, n: usize) -> Self {
        if w * h == n && n > 0 {
            Self {
                width: w,
                height: h,
                cells: (0..n).collect(),
            }
        } else {
            Self::linear(n)
        }
    }

    pub fn cell_count(&self) -> usize {
        self.width * self.height
    }

    /// Layout for `positions` (one `[x, y]` per LED, 0..=1, y down).
    pub fn from_positions(positions: &[[f32; 2]]) -> Self {
        let n = positions.len();
        if n == 0 {
            return Self::linear(0);
        }
        let pts: Vec<[f32; 2]> = positions
            .iter()
            .map(|p| {
                [
                    if p[0].is_finite() {
                        p[0].clamp(0.0, 1.0)
                    } else {
                        0.5
                    },
                    if p[1].is_finite() {
                        p[1].clamp(0.0, 1.0)
                    } else {
                        0.5
                    },
                ]
            })
            .collect();
        if pts.iter().all(|p| edge_distance(*p).1 <= EDGE_TOLERANCE) {
            Self::perimeter(&pts)
        } else {
            Self::raster(&pts)
        }
    }

    fn perimeter(pts: &[[f32; 2]]) -> Self {
        #[derive(Clone, Copy, PartialEq)]
        enum Edge {
            Top,
            Bottom,
            Left,
            Right,
        }
        let mut groups: [Vec<(usize, f32)>; 4] = Default::default();
        let idx = |e: Edge| match e {
            Edge::Top => 0,
            Edge::Bottom => 1,
            Edge::Left => 2,
            Edge::Right => 3,
        };
        for (i, p) in pts.iter().enumerate() {
            let (edge, _) = edge_distance(*p);
            let e = match edge {
                0 => Edge::Top,
                1 => Edge::Bottom,
                2 => Edge::Left,
                _ => Edge::Right,
            };
            // Top / bottom strips run along x, side strips along y.
            let along = if matches!(e, Edge::Top | Edge::Bottom) {
                p[0]
            } else {
                p[1]
            };
            groups[idx(e)].push((i, along));
        }
        for g in &mut groups {
            g.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        }
        let (top, bottom, left, right) = (
            groups[0].len(),
            groups[1].len(),
            groups[2].len(),
            groups[3].len(),
        );
        let side_cols = usize::from(left > 0) + usize::from(right > 0);
        let rows_tb = usize::from(top > 0) + usize::from(bottom > 0);
        let span_x = top.max(bottom);
        let span_y = left.max(right);
        let width = (span_x + side_cols).max(1);
        let height = (span_y + rows_tb).max(1);
        let x0 = usize::from(left > 0);
        let y0 = usize::from(top > 0);
        let spread = |rank: usize, count: usize, span: usize| -> usize {
            if count <= 1 {
                (span.saturating_sub(1)) / 2
            } else {
                (rank * (span - 1) + (count - 1) / 2) / (count - 1)
            }
        };
        let mut cells = vec![0usize; pts.len()];
        for (rank, (i, _)) in groups[0].iter().enumerate() {
            cells[*i] = x0 + spread(rank, top, span_x);
        }
        for (rank, (i, _)) in groups[1].iter().enumerate() {
            cells[*i] = (height - 1) * width + x0 + spread(rank, bottom, span_x);
        }
        for (rank, (i, _)) in groups[2].iter().enumerate() {
            cells[*i] = (y0 + spread(rank, left, span_y)) * width;
        }
        for (rank, (i, _)) in groups[3].iter().enumerate() {
            cells[*i] = (y0 + spread(rank, right, span_y)) * width + width - 1;
        }
        Self {
            width,
            height,
            cells,
        }
    }

    fn raster(pts: &[[f32; 2]]) -> Self {
        let side = ((pts.len() as f32).sqrt().ceil() as usize * 2).clamp(2, 64);
        let cell = |v: f32| ((v * (side - 1) as f32).round() as usize).min(side - 1);
        Self {
            width: side,
            height: side,
            cells: pts.iter().map(|p| cell(p[1]) * side + cell(p[0])).collect(),
        }
    }
}

/// Nearest edge (0 top, 1 bottom, 2 left, 3 right) and the distance to it.
fn edge_distance(p: [f32; 2]) -> (u8, f32) {
    let d = [p[1], 1.0 - p[1], p[0], 1.0 - p[0]];
    let mut best = 0;
    for (i, v) in d.iter().enumerate() {
        if *v < d[best] {
            best = i;
        }
    }
    (best as u8, d[best])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Skydimo SK0134 (perimeter3, 15 + 41 + 15).
    fn sk0134() -> Vec<[f32; 2]> {
        // Same layout as plugins/skydimo-serial (perimeter3, 15 + 41 + 15): right side bottom to
        // top, top edge right to left, left side top to bottom, at cell centers.
        let mut v = Vec::new();
        for i in 0..15 {
            v.push([1.0, 1.0 - (i as f32 + 0.5) / 15.0]);
        }
        for i in 0..41 {
            v.push([1.0 - (i as f32 + 0.5) / 41.0, 0.0]);
        }
        for i in 0..15 {
            v.push([0.0, (i as f32 + 0.5) / 15.0]);
        }
        v
    }

    #[test]
    fn perimeter_of_a_three_sided_monitor_strip() {
        let l = Layout::from_positions(&sk0134());
        assert_eq!((l.width, l.height), (43, 16));
        assert_eq!(l.cells.len(), 71);
        // Top edge runs right to left along row 0, between the two side columns.
        assert_eq!(l.cells[15], 41);
        assert_eq!(l.cells[55], 1);
        // Right strip: bottom to top along the last column, rows 15..=1.
        assert_eq!(l.cells[0], 15 * 43 + 42);
        assert_eq!(l.cells[14], 43 + 42);
        // Left strip: top to bottom along column 0.
        assert_eq!(l.cells[56], 43);
        assert_eq!(l.cells[70], 15 * 43);
    }

    #[test]
    fn top_only_strip_is_a_row() {
        let pts: Vec<[f32; 2]> = (0..10).map(|i| [i as f32 / 9.0, 0.0]).collect();
        let l = Layout::from_positions(&pts);
        assert_eq!((l.width, l.height), (10, 1));
        assert_eq!(l.cells, (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn interior_points_are_rasterised() {
        let pts: Vec<[f32; 2]> = (0..16)
            .map(|i| {
                [
                    0.25 + 0.5 * (i % 4) as f32 / 3.0,
                    0.25 + 0.5 * (i / 4) as f32 / 3.0,
                ]
            })
            .collect();
        let l = Layout::from_positions(&pts);
        assert!(l.cells.iter().all(|c| *c < l.cell_count()));
        assert_eq!(l.cells.len(), 16);
    }

    #[test]
    fn matrix_and_linear() {
        assert_eq!(Layout::matrix(10, 6, 60).cells.len(), 60);
        assert_eq!(Layout::matrix(10, 6, 61).height, 1);
        assert_eq!(Layout::linear(5).width, 5);
    }
}
