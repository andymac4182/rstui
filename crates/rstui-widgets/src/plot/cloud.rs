//! Variable-size points and collision-aware swarm layouts.
use super::PlotArea;
use rstui_core::{Buffer, Position, Rect, Style};

/// An observation. Radius is measured in character columns. Two columns
/// approximate one terminal row to keep larger dots visually circular.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotDot {
    /// Stable observation key returned by [`DotLayout::hit_test`].
    pub id: u64,
    /// Data-space X.
    pub x: f64,
    /// Data-space Y.
    pub y: f64,
    /// Radius in horizontal cells. Zero paints a single cell.
    pub radius: u16,
}
impl PlotDot {
    /// One variable-size point.
    #[must_use]
    pub const fn new(id: u64, x: f64, y: f64, radius: u16) -> Self {
        Self { id, x, y, radius }
    }
}

/// How to handle colliding observations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dodge {
    /// Last visible observation wins, including hit testing.
    Overlay,
    /// Keep Y fixed and find the nearest free X center.
    Horizontal,
    /// Keep X fixed and find the nearest free Y center.
    Vertical,
}

/// Prepared point coverage and lookup. Layout runs in the reducer, and
/// painting copies horizontal runs. Memory is proportional to the panel
/// area, independent of the number of source points. Reuse the layout
/// across updates. A changed scale or rectangle needs a fresh projection.
#[derive(Debug, Default, Clone)]
pub struct DotLayout {
    area: Option<PlotArea>,
    cells: Vec<Option<u64>>,
    runs: Vec<Rect>,
    placed: usize,
    crowded: usize,
}
fn spans(rect: Rect, p: Position, radius: u16) -> impl Iterator<Item = (u16, u16, u16)> {
    let top = p.y.saturating_sub(radius / 2).max(rect.y);
    let bottom = p.y.saturating_add(radius / 2).min(rect.bottom() - 1);
    (top..=bottom).map(move |y| {
        let dy = u32::from(y.abs_diff(p.y)) * 2;
        let reach = (u32::from(radius).pow(2) - dy * dy).isqrt() as u16;
        let left = p.x.saturating_sub(reach).max(rect.x);
        let right =
            p.x.saturating_add(reach)
                .saturating_add(1)
                .min(rect.right());
        (y, left, right)
    })
}
impl DotLayout {
    /// Number of visible input points placed, including overdraw.
    #[must_use]
    pub fn placed(&self) -> usize {
        self.placed
    }
    /// Visible points skipped for lack of free space in a swarm.
    #[must_use]
    pub fn crowded(&self) -> usize {
        self.crowded
    }

    fn free(&self, rect: Rect, p: Position, radius: u16) -> bool {
        if self.hit_test(p).is_some() {
            return false;
        }
        radius == 0
            || spans(rect, p, radius).all(|(y, left, right)| {
                let row = usize::from(y - rect.y) * usize::from(rect.width);
                self.cells[row + usize::from(left - rect.x)..row + usize::from(right - rect.x)]
                    .iter()
                    .all(Option::is_none)
            })
    }
    fn place(&self, rect: Rect, p: Position, radius: u16, mode: Dodge) -> Option<Position> {
        if mode == Dodge::Overlay || self.free(rect, p, radius) {
            return Some(p);
        }
        let horizontal = mode == Dodge::Horizontal;
        let (at, lower, upper) = if horizontal {
            (p.x, rect.x, rect.right())
        } else {
            (p.y, rect.y, rect.bottom())
        };
        for d in 1..=(at - lower).max(upper - 1 - at) {
            for value in [at.checked_sub(d), at.checked_add(d)].into_iter().flatten() {
                if value < lower || value >= upper {
                    continue;
                }
                let pos = if horizontal {
                    Position::new(value, p.y)
                } else {
                    Position::new(p.x, value)
                };
                if self.free(rect, pos, radius) {
                    return Some(pos);
                }
            }
        }
        None
    }
    /// Project points and resolve collisions in input order. Offscreen
    /// centers are ignored. A symmetric dodge tests left or up first on ties.
    pub fn prepare(
        &mut self,
        plot: PlotArea,
        points: impl IntoIterator<Item = PlotDot>,
        mode: Dodge,
    ) {
        let rect = plot.rect;
        self.area = Some(plot);
        self.runs.clear();
        self.cells.clear();
        self.cells
            .resize(usize::from(rect.width) * usize::from(rect.height), None);
        self.placed = 0;
        self.crowded = 0;
        if rect.is_empty() {
            return;
        }
        for dot in points {
            let Some(p) = plot.position(dot.x, dot.y) else {
                continue;
            };
            let Some(center) = self.place(rect, p, dot.radius, mode) else {
                self.crowded += 1;
                continue;
            };
            self.placed += 1;
            for (y, left, right) in spans(rect, center, dot.radius) {
                let row = usize::from(y - rect.y) * usize::from(rect.width);
                self.cells[row + usize::from(left - rect.x)..row + usize::from(right - rect.x)]
                    .fill(Some(dot.id));
            }
        }
        for (y, row) in self.cells.chunks_exact(usize::from(rect.width)).enumerate() {
            let mut x = 0;
            while x < row.len() {
                if row[x].is_none() {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < row.len() && row[x].is_some() {
                    x += 1;
                }
                self.runs.push(Rect::new(
                    rect.x + start as u16,
                    rect.y + y as u16,
                    (x - start) as u16,
                    1,
                ));
            }
        }
    }
    /// Stable ID of the bubble actually visible at this position.
    #[must_use]
    pub fn hit_test(&self, p: Position) -> Option<u64> {
        let r = self.area?.rect;
        if !r.contains(p) {
            return None;
        }
        self.cells[usize::from(p.y - r.y) * usize::from(r.width) + usize::from(p.x - r.x)]
    }
    pub(super) fn paint(&self, plot: PlotArea, buf: &mut Buffer, symbol: char, style: Style) {
        if self.area != Some(plot) {
            return;
        }
        // Runs are already sorted by row and disjoint. Resolve one
        // clipped slice per row, then patch the covered intervals without
        // touching the gaps (which may contain earlier plot layers).
        let clip = plot.rect.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        for row in self.runs.chunk_by(|a, b| a.y == b.y) {
            let y = row[0].y;
            if y < clip.y {
                continue;
            }
            if y >= clip.bottom() {
                break;
            }
            let left = clip.x.max(row[0].x);
            let right = clip.right().min(row[row.len() - 1].right());
            if left >= right {
                continue;
            }
            let cells = buf.row_slice_mut(y, left..right);
            for run in row {
                let lo = run.x.max(left);
                let hi = run.right().min(right);
                if lo < hi {
                    rstui_core::Cell::paint_slice(
                        &mut cells[usize::from(lo - left)..usize::from(hi - left)],
                        symbol,
                        style,
                    );
                }
            }
        }
    }
}
