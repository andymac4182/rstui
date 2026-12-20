//! Nearest-site regions and Delaunay edges in terminal cell coordinates.
use super::{PlotArea, PlotDot, marks::line_cells, region::RegionMap};
use rstui_core::{Buffer, Position, Rect, Style};
use std::collections::HashMap;

// Every visible site occupies a unique cell. Even a u16::MAX square
// fits below this sentinel. Original input indices and IDs stay wide.
const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
struct Site {
    at: Position,
    id: u64,
    order: usize,
    top: u16,
    bottom: u16,
}
#[derive(Debug, Clone, Copy)]
struct Candidate {
    first: i64,
    coord: i64,
    constant: i64,
    site: usize,
}

/// Prepared geometry for observations snapped to terminal cells. Each
/// row counts as two columns for distances. Center positions, not dot
/// radii, determine the geometry. If multiple observations land on the
/// same cell, the earliest visible one owns it.
///
/// [`Self::prepare`] builds a nearest-site index and Voronoi outlines.
/// [`Self::triangulate`] optionally builds Delaunay edges for the same
/// sites. Both retain capacity for subsequent updates. Rebuild on changes
/// to the observations, scales or viewport.
#[derive(Debug, Clone, Default)]
pub struct PlotMesh {
    area: Option<PlotArea>,
    sites: Vec<Site>,
    owners: Vec<u32>,
    envelope: Vec<Candidate>,
    previous: Vec<Candidate>,
    borders: RegionMap,
    lines: RegionMap,
    faces: HashMap<(usize, usize), usize>,
    triangles: Vec<[usize; 3]>,
    edges: Vec<[usize; 2]>,
    lower: Vec<usize>,
    upper: Vec<usize>,
    stack: Vec<(usize, usize)>,
    mask: Vec<bool>,
}

impl PlotMesh {
    /// Project observations and build a raster Voronoi diagram. The
    /// distance transform visits each cell a constant number of times.
    /// A tie favors the topmost site, then the leftmost one.
    pub fn prepare(&mut self, area: PlotArea, points: impl IntoIterator<Item = PlotDot>) {
        self.area = Some(area);
        self.sites.clear();
        self.owners.clear();
        self.edges.clear();
        self.triangles.clear();
        self.borders.clear();
        self.lines.clear();
        let rect = area.rect;
        if rect.is_empty() {
            return;
        }
        let width = usize::from(rect.width);
        let height = usize::from(rect.height);
        self.owners.resize(width * height, NONE);
        for (order, p) in points.into_iter().enumerate() {
            let Some(at) = area.position(p.x, p.y) else {
                continue;
            };
            let slot = &mut self.owners[index(area, at)];
            if *slot == NONE {
                *slot = self.sites.len() as u32;
                self.sites.push(Site {
                    at,
                    id: p.id,
                    order,
                    top: 0,
                    bottom: u16::MAX,
                });
            }
        }
        if self.sites.is_empty() {
            return;
        }
        self.sites.sort_unstable_by_key(|s| (s.at.x, s.at.y));
        if self.sites.len() <= width {
            self.sparse_owners(rect);
            return;
        }
        self.dense_owners(area);
        let owners = &self.owners;
        self.borders.prepare(rect, |p| {
            let i = index(area, p);
            let left = owners[i];
            let other = (p.x + 1 < rect.right() && owners[i + 1] != left)
                || (p.y + 1 < rect.bottom() && owners[i + width] != left);
            other.then_some(0)
        });
    }

    // A site cannot own any cell of a row if a site to its left and a
    // site to its right both beat it at its own column. Each competitor
    // only improves relative to it as we move in that direction. For a
    // neighbor dx columns away and dy rows towards the scanline, this
    // happens strictly beyond (dx² + 4dy²)/(8dy) rows. Keep ties. A small
    // neighborhood gives conservative bounds in linear preprocessing time.
    fn bound_rows(&mut self) {
        const NEIGHBORS: usize = 6;
        for i in 0..self.sites.len() {
            let p = self.sites[i].at;
            let mut above = [u16::MAX; 2];
            let mut below = [u16::MAX; 2];
            let start = i.saturating_sub(NEIGHBORS);
            let end = (i + NEIGHBORS + 1).min(self.sites.len());
            for s in &self.sites[start..end] {
                let dy = u64::from(p.y.abs_diff(s.at.y));
                if dy == 0 {
                    continue;
                }
                let dx = u64::from(p.x.abs_diff(s.at.x));
                let reach = ((dx * dx + 4 * dy * dy) / (8 * dy)).min(u64::from(u16::MAX)) as u16;
                let limit = if s.at.y < p.y { &mut above } else { &mut below };
                if s.at.x <= p.x {
                    limit[0] = limit[0].min(reach);
                }
                if s.at.x >= p.x {
                    limit[1] = limit[1].min(reach);
                }
            }
            self.sites[i].top = p.y.saturating_sub(above[0].max(above[1]));
            self.sites[i].bottom = p.y.saturating_add(below[0].max(below[1]));
        }
    }

    // When there are fewer sites than columns, compute the envelope
    // directly at each scanline. This avoids the horizontal sweeps and
    // strided writes of the dense transform. Each interval fills a slice.
    fn sparse_owners(&mut self, rect: Rect) {
        if rect.height >= 24 && self.sites.len() >= 12 {
            self.bound_rows();
        }
        let width = usize::from(rect.width);
        let stack = &mut self.envelope;
        let previous = &mut self.previous;
        self.borders.clear();
        // Either envelope can be first on the next draw. Reserve for all
        // the sites once so changing ownership or odd heights cannot grow it.
        stack.clear();
        stack.reserve(self.sites.len());
        previous.clear();
        previous.reserve(self.sites.len());
        for (row, cells) in self.owners.chunks_exact_mut(width).enumerate() {
            stack.clear();
            let y = rect.y + row as u16;
            'points: for (site, s) in self.sites.iter().enumerate() {
                if y < s.top || y > s.bottom {
                    continue;
                }
                let x = i64::from(s.at.x - rect.x);
                let dy = i64::from(s.at.y) - i64::from(y);
                let constant = x * x + 4 * dy * dy;
                let mut first = 0;
                while let Some(prev) = stack.last() {
                    let diff = constant - prev.constant;
                    if prev.coord == x {
                        // Same slope. Points arrive in increasing Y order.
                        if diff >= 0 {
                            continue 'points;
                        }
                    } else {
                        // At equal distances the upper site owns the cell.
                        let bias = i64::from(s.at.y < self.sites[prev.site].at.y);
                        // Only divide for a breakpoint inside this row.
                        // Ties are resolved above, so the first winning
                        // column is floor(threshold / distance) + 1.
                        let threshold = diff - bias;
                        let distance = 2 * (x - prev.coord);
                        if threshold >= prev.first * distance {
                            if threshold >= (width as i64 - 1) * distance {
                                continue 'points;
                            }
                            first = threshold / distance + 1;
                            break;
                        }
                    }
                    stack.pop();
                }
                stack.push(Candidate {
                    first,
                    coord: x,
                    constant,
                    site,
                });
            }
            let mut end = width;
            for best in stack.iter().rev() {
                let start = best.first as usize;
                cells[start..end].fill(best.site as u32);
                end = start;
            }
            if row != 0 {
                border_row(&mut self.borders, rect, y - 1, previous, stack);
            }
            std::mem::swap(previous, stack);
        }
        // No lower neighbor on the last scanline.
        border_row(
            &mut self.borders,
            rect,
            rect.bottom() - 1,
            previous,
            previous,
        );
    }

    fn dense_owners(&mut self, area: PlotArea) {
        let rect = area.rect;
        let width = usize::from(rect.width);
        let height = usize::from(rect.height);
        for (i, s) in self.sites.iter().enumerate() {
            self.owners[index(area, s.at)] = i as u32;
        }

        // At a fixed row the closest site is either immediately to
        // the left or immediately to the right of the query column.
        for row in self.owners.chunks_exact_mut(width) {
            let mut left = NONE;
            for cell in row.iter_mut() {
                if *cell != NONE {
                    left = *cell;
                } else {
                    *cell = left;
                }
            }
            let mut right = NONE;
            for (x, cell) in row.iter_mut().enumerate().rev() {
                let x = rect.x + x as u16;
                if *cell != NONE && self.sites[*cell as usize].at.x == x {
                    right = *cell;
                } else if right != NONE
                    && (*cell == NONE
                        || x - self.sites[*cell as usize].at.x
                            > self.sites[right as usize].at.x - x)
                {
                    *cell = right;
                }
            }
        }

        // For each column minimize h² + 4(y-k)² over candidate rows
        // k. All functions have the same y² term. The lower envelope
        // of the remaining lines has increasing breakpoints. Integer
        // division keeps ties deterministic, including negative starts.
        let stack = &mut self.envelope;
        for x in 0..width {
            stack.clear();
            for y in 0..height {
                let site = self.owners[y * width + x];
                if site == NONE {
                    continue;
                }
                let site = site as usize;
                let dx = i64::from(self.sites[site].at.x - rect.x) - x as i64;
                let y = y as i64;
                let constant = dx * dx + 4 * y * y;
                let mut first = i64::MIN;
                while let Some(previous) = stack.last() {
                    let start =
                        (constant - previous.constant).div_euclid(8 * (y - previous.coord)) + 1;
                    if start > previous.first {
                        first = start;
                        break;
                    }
                    stack.pop();
                }
                stack.push(Candidate {
                    first,
                    coord: y,
                    constant,
                    site,
                });
            }
            let mut pos = 0;
            for y in 0..height {
                while pos + 1 < stack.len() && stack[pos + 1].first <= y as i64 {
                    pos += 1;
                }
                self.owners[y * width + x] = stack[pos].site as u32;
            }
        }
    }

    /// Number of distinct, visible cell centers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sites.len()
    }
    /// No visible cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty()
    }
    /// Stable ID of the nearest visible observation.
    #[must_use]
    pub fn nearest(&self, pos: Position) -> Option<u64> {
        self.at(pos).map(|s| s.id)
    }
    /// Original input index, useful for reading the sample value.
    #[must_use]
    pub fn nearest_index(&self, pos: Position) -> Option<usize> {
        self.at(pos).map(|s| s.order)
    }
    fn at(&self, pos: Position) -> Option<&Site> {
        let plot = self.area?;
        if !plot.rect.contains(pos) || self.sites.is_empty() {
            return None;
        }
        self.sites.get(self.owners[index(plot, pos)] as usize)
    }

    /// Triangulate the currently visible sites. Uses exact integer
    /// orientation and empty-circle tests. Collinear sites form a chain.
    /// Cocircular sites keep the first valid diagonal in sweep order.
    /// Coincident samples were already resolved during preparation.
    pub fn triangulate(&mut self) {
        self.faces.clear();
        self.triangles.clear();
        self.edges.clear();
        self.lower.clear();
        self.upper.clear();
        self.lines.clear();
        if self.sites.len() < 2 {
            return;
        }
        // Sweep from left to right. Each new site lies outside the
        // previous convex hull. Its visible edges are the popped tails
        // of the two monotone chains. Retain straight boundary edges so
        // that every site participates even in a long collinear run.
        for p in 0..self.sites.len() {
            for lower in [true, false] {
                loop {
                    let hull = if lower {
                        &mut self.lower
                    } else {
                        &mut self.upper
                    };
                    let n = hull.len();
                    if n < 2 {
                        break;
                    }
                    let (a, b) = if lower {
                        (hull[n - 2], hull[n - 1])
                    } else {
                        (hull[n - 1], hull[n - 2])
                    };
                    if orient(self.sites[a], self.sites[b], self.sites[p]) >= 0 {
                        break;
                    }
                    hull.pop();
                    self.join(a, b, p);
                }
            }
            self.lower.push(p);
            self.upper.push(p);
        }
        if self.faces.is_empty() {
            self.edges.extend((1..self.sites.len()).map(|i| [i - 1, i]));
        } else {
            for (&(a, b), &c) in &self.faces {
                if a < b || !self.faces.contains_key(&(b, a)) {
                    self.edges.push([a.min(b), a.max(b)]);
                }
                if a < b && a < c {
                    self.triangles.push([a, b, c]);
                }
            }
            self.edges.sort_unstable();
            self.triangles.sort_unstable();
        }
        // Rasterize once, independent of the frame's style. Large graphs
        // often have more edges than there are cells in the viewport.
        let area = self.area.expect("at least two projected sites");
        self.mask.clear();
        self.mask.resize(self.owners.len(), false);
        for &[a, b] in &self.edges {
            line_cells(self.sites[a].at, self.sites[b].at, |p| {
                self.mask[index(area, p)] = true
            });
        }
        self.lines
            .prepare(area.rect, |p| self.mask[index(area, p)].then_some(0));
    }

    // Expand the new site's cavity through any old faces whose open
    // circumcircle contains p. The hash table maps each directed edge
    // to the opposite site on its left. No recursive calls or sentinels
    // outside the coordinate system are needed.
    fn join(&mut self, a: usize, b: usize, p: usize) {
        self.stack.push((a, b));
        while let Some((a, b)) = self.stack.pop() {
            if let Some(&c) = self.faces.get(&(a, b)) {
                if in_circle(self.sites[a], self.sites[b], self.sites[c], self.sites[p]) {
                    self.faces.remove(&(a, b));
                    self.faces.remove(&(b, c));
                    self.faces.remove(&(c, a));
                    self.stack.push((a, c));
                    self.stack.push((c, b));
                    continue;
                }
            }
            self.faces.insert((b, a), p);
            self.faces.insert((a, p), b);
            self.faces.insert((p, b), a);
        }
    }

    /// Delaunay links as stable ID pairs after [`Self::triangulate`].
    pub fn edges(&self) -> impl ExactSizeIterator<Item = [u64; 2]> + '_ {
        self.edges.iter().map(|e| e.map(|i| self.sites[i].id))
    }

    /// Triangle vertices as stable IDs in screen-clockwise order.
    pub fn triangles(&self) -> impl ExactSizeIterator<Item = [u64; 3]> + '_ {
        self.triangles.iter().map(|t| t.map(|i| self.sites[i].id))
    }

    pub(super) fn paint(
        &self,
        area: PlotArea,
        buf: &mut Buffer,
        mesh: bool,
        symbol: char,
        style: Style,
    ) {
        if self.area != Some(area) {
            return;
        }
        let runs = if mesh { &self.lines } else { &self.borders };
        runs.paint(buf, |_| (symbol, style));
    }
}

// Both envelopes list sites in increasing x order. Each site owns one
// interval or none at all. Its intersection with the same site below
// has no vertical boundary. The last cell of the interval still marks a
// horizontal boundary unless it is the last column of the plot.
fn border_row(borders: &mut RegionMap, rect: Rect, y: u16, row: &[Candidate], below: &[Candidate]) {
    let mut j = 0;
    for (i, interval) in row.iter().enumerate() {
        let start = interval.first as u16;
        let end = row.get(i + 1).map_or(rect.width, |n| n.first as u16);
        while j < below.len() && below[j].site < interval.site {
            j += 1;
        }
        if j < below.len() && below[j].site == interval.site {
            let left = start.max(below[j].first as u16);
            let right = (end - u16::from(end < rect.width))
                .min(below.get(j + 1).map_or(rect.width, |n| n.first as u16));
            if left < right {
                if start < left {
                    borders.push_strip(Rect::new(rect.x + start, y, left - start, 1), 0);
                }
                if right < end {
                    borders.push_strip(Rect::new(rect.x + right, y, end - right, 1), 0);
                }
                continue;
            }
        }
        borders.push_strip(Rect::new(rect.x + start, y, end - start, 1), 0);
    }
}

fn index(area: PlotArea, p: Position) -> usize {
    let r = area.rect;
    usize::from(p.y - r.y) * usize::from(r.width) + usize::from(p.x - r.x)
}

fn delta(a: Site, b: Site) -> (i64, i64) {
    (
        i64::from(a.at.x) - i64::from(b.at.x),
        2 * (i64::from(a.at.y) - i64::from(b.at.y)),
    )
}
fn cross((x, y): (i64, i64), (u, v): (i64, i64)) -> i64 {
    x * v - y * u
}
fn orient(a: Site, b: Site, c: Site) -> i64 {
    cross(delta(b, a), delta(c, a))
}

// Coordinate differences use at most 17 magnitude bits. Squared
// distances and two-way products fit i64. The determinant needs i128.
fn in_circle(a: Site, b: Site, c: Site, p: Site) -> bool {
    let a = delta(a, p);
    let b = delta(b, p);
    let c = delta(c, p);
    let norm = |(x, y): (i64, i64)| i128::from(x * x + y * y);
    norm(a) * i128::from(cross(b, c))
        + norm(b) * i128::from(cross(c, a))
        + norm(c) * i128::from(cross(a, b))
        > 0
}

#[cfg(test)]
#[path = "mesh_tests.rs"]
mod tests;
