//! Prepare binned and continuous scalar fields for repeated rendering.
use super::{PlotArea, region::RegionMap};
use rstui_core::{Buffer, Position, Rect, Style};

/// A threshold, inclusive at the low end. Set both glyph and color for
/// displays where only one of the two is distinguishable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldBand {
    /// Lowest value included in this band.
    pub low: f64,
    /// Fill glyph for each covered cell.
    pub symbol: char,
    /// Overlay on the layer's base style.
    pub style: Style,
}

impl FieldBand {
    /// Assign a glyph and style to a range.
    #[must_use]
    pub const fn new(low: f64, symbol: char, style: Style) -> Self {
        Self { low, symbol, style }
    }
}

/// Fill threshold intervals, or only draw their inner edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldMode {
    /// All covered cells.
    #[default]
    Filled,
    /// Cells with a lower-valued adjacent band, including holes.
    Contours,
}

/// Reusable binned counts, smoothed density or sampled data. Sampling,
/// thresholding and hit testing use the same terminal cell coordinates.
/// Rendering only visits visible runs. Rebuild after a projection change.
#[derive(Debug, Clone, Default)]
pub struct PlotField {
    plot: Option<PlotArea>,
    cells: Vec<f64>,
    work: Vec<f64>,
    codes: Vec<usize>,
    bands: Vec<FieldBand>,
    mode: FieldMode,
    map: RegionMap,
}
impl PlotField {
    /// Set threshold styles in ascending order. Equal or descending
    /// thresholds and nonfinite lower bounds are rejected, preserving
    /// the previous palette. Empty palettes hide the layer. Reuses
    /// existing samples, so recoloring never resamples the source.
    #[must_use]
    pub fn palette(&mut self, bands: &[FieldBand], mode: FieldMode) -> bool {
        if bands.iter().any(|b| !b.low.is_finite())
            || bands.windows(2).any(|pair| pair[0].low >= pair[1].low)
        {
            return false;
        }
        self.bands.clear();
        self.bands.extend_from_slice(bands);
        self.mode = mode;
        self.encode();
        true
    }

    fn reset(&mut self, plot: PlotArea) -> (usize, usize) {
        self.plot = Some(plot);
        self.map.clear();
        let width = usize::from(plot.rect.width);
        let height = usize::from(plot.rect.height);
        self.cells.clear();
        self.cells.resize(width * height, 0.);
        (width, height)
    }

    /// Evaluate one value per terminal cell using the inverse scales.
    /// Nonfinite results are transparent.
    pub fn sample(&mut self, plot: PlotArea, mut f: impl FnMut(f64, f64) -> f64) {
        self.reset(plot);
        let rect = plot.rect;
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                let p = Position::new(x, y);
                self.cells[index(rect, p)] = plot.value_at(p).map_or(f64::NAN, |(x, y)| f(x, y));
            }
        }
        self.encode();
    }

    /// Collect visible observations by cell. Smooth twice with a
    /// separable box kernel to get a triangular density estimate.
    /// `radius` is the horizontal half-width of one pass, in columns.
    /// Use zero for exact raw counts. Values beyond the viewport are zero.
    pub fn density(
        &mut self,
        plot: PlotArea,
        points: impl IntoIterator<Item = (f64, f64)>,
        radius: u16,
    ) {
        let (w, h) = self.reset(plot);
        if w == 0 || h == 0 {
            return;
        }
        for (x, y) in points {
            if let Some(pos) = plot.position(x, y) {
                self.cells[index(plot.rect, pos)] += 1.;
            }
        }
        if radius > 0 {
            self.work.resize(w * h, 0.);
            let r = usize::from(radius);
            let v = r.div_ceil(2);
            for _ in 0..2 {
                blur(&self.cells, &mut self.work, w, h, r);
                blur(&self.work, &mut self.cells, h, w, v);
            }
            // Normalize once. Integer sums keep the empty cells exactly
            // zero after sliding the kernel past an isolated cluster.
            let denom = ((2 * r + 1) as f64 * (2 * v + 1) as f64).powi(2);
            for value in &mut self.cells {
                *value /= denom;
            }
        }
        self.encode();
    }

    /// Count observations in a regular hexagonal grid. Points snap to
    /// their terminal cells first. Pitch is the horizontal separation
    /// between bin centers in columns, with a minimum of two.
    pub fn hex_bins(
        &mut self,
        plot: PlotArea,
        points: impl IntoIterator<Item = (f64, f64)>,
        pitch: u16,
    ) {
        let (w, h) = self.reset(plot);
        if w == 0 || h == 0 {
            return;
        }
        let grid = HexGrid::new(plot.rect, pitch);
        self.work.clear();
        self.work.resize(grid.stride * grid.rows, 0.);
        for (x, y) in points {
            if let Some(p) = plot.position(x, y) {
                self.work[grid.bin(p)] += 1.;
            }
        }
        for y in plot.rect.y..plot.rect.bottom() {
            for x in plot.rect.x..plot.rect.right() {
                let p = Position::new(x, y);
                self.cells[index(plot.rect, p)] = self.work[grid.bin(p)];
            }
        }
        self.encode();
    }

    /// Raw sample or count, even if the chosen palette or contour
    /// mode hides the corresponding cell.
    #[must_use]
    pub fn value_at(&self, p: Position) -> Option<f64> {
        let r = self.plot?.rect;
        if !r.contains(p) {
            return None;
        }
        let v = self.cells[index(r, p)];
        v.is_finite().then_some(v)
    }

    /// Visible band index at this cell.
    #[must_use]
    pub fn hit_test(&self, p: Position) -> Option<usize> {
        self.map.hit_test(p)
    }

    fn encode(&mut self) {
        let Some(plot) = self.plot else {
            return;
        };
        let r = plot.rect;
        if self.bands.is_empty() || r.is_empty() {
            self.map.clear();
            return;
        }
        self.codes.clear();
        let bands = &self.bands;
        self.codes.extend(self.cells.iter().map(|&v| {
            if v.is_finite() {
                bands.partition_point(|b| b.low <= v)
            } else {
                0
            }
        }));
        let codes = &self.codes;
        let w = usize::from(r.width);
        let contour = self.mode == FieldMode::Contours;
        self.map.prepare(r, |p| {
            let i = index(r, p);
            let code = codes[i];
            if !contour
                || p.x > r.x && codes[i - 1] < code
                || p.x + 1 < r.right() && codes[i + 1] < code
                || p.y > r.y && codes[i - w] < code
                || p.y + 1 < r.bottom() && codes[i + w] < code
            {
                code.checked_sub(1)
            } else {
                None
            }
        });
    }

    pub(super) fn paint(&self, plot: PlotArea, buf: &mut Buffer, style: Style) {
        if self.plot != Some(plot) {
            return;
        }
        for &(rect, i) in self.map.runs() {
            let b = self.bands[i];
            buf.paint_region(rect, b.symbol, style.patch(b.style));
        }
    }
}

fn index(r: Rect, p: Position) -> usize {
    usize::from(p.y - r.y) * usize::from(r.width) + usize::from(p.x - r.x)
}

// A horizontal moving sum with transposed output. A second pass in the
// same loop order blurs the other axis and restores the orientation.
fn blur(src: &[f64], dst: &mut [f64], w: usize, h: usize, r: usize) {
    for (y, row) in src.chunks_exact(w).enumerate() {
        let mut sum: f64 = row[..r.min(w)].iter().sum();
        for x in 0..w {
            if let Some(next) = row.get(x + r) {
                sum += next;
            }
            if x > r {
                sum -= row[x - r - 1];
            }
            dst[x * h + y] = sum;
        }
    }
}

// In staggered rows of a triangular lattice only the nearest column
// in the rows immediately above and below can own a cell. Measure the
// distance in column units (two per terminal row). Reserve a halo for
// bins whose centers lie just outside the viewport.
struct HexGrid {
    rect: Rect,
    stride: usize,
    rows: usize,
    scale: f64,
}
impl HexGrid {
    const STEP: f64 = 0.866_025_403_784_438_6;
    fn new(rect: Rect, pitch: u16) -> Self {
        let scale = 1. / f64::from(pitch.max(2));
        Self {
            rect,
            scale,
            stride: (f64::from(rect.width) * scale).ceil() as usize + 3,
            rows: (f64::from(rect.height) * 2. * scale / Self::STEP).ceil() as usize + 2,
        }
    }
    fn bin(&self, p: Position) -> usize {
        let x = f64::from(p.x - self.rect.x) * self.scale;
        let y = f64::from(p.y - self.rect.y) * 2. * self.scale;
        let top = (y / Self::STEP).floor() as usize;
        let closest = |row: usize| {
            let dx = x - 0.5 * (row % 2) as f64;
            let col = dx.round();
            let dy = y - row as f64 * Self::STEP;
            let distance = dy * dy + (dx - col) * (dx - col);
            (distance, row * self.stride + (col + 1.) as usize)
        };
        let a = closest(top);
        let b = closest(top + 1);
        if a.0 <= b.0 { a.1 } else { b.1 }
    }
}

#[cfg(test)]
#[path = "field_tests.rs"]
mod tests;
