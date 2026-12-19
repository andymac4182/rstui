//! Bounded, deterministic simulation for interactive node-link diagrams.
use super::{PlotDot, PlotVector};
use std::collections::HashMap;

/// Invalid graph input. Use stable IDs on nodes and links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceError {
    /// Repeated node ID.
    Duplicate(u64),
    /// Invalid X or Y. Both coordinates must be finite and in 0 to 1.
    Position(u64),
    /// Link endpoint with no matching node.
    Missing(u64),
}
impl std::fmt::Display for ForceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Duplicate(id) => write!(f, "duplicate node {id}"),
            Self::Position(id) => write!(f, "invalid position for node {id}"),
            Self::Missing(id) => write!(f, "unknown link endpoint {id}"),
        }
    }
}
impl std::error::Error for ForceError {}

#[derive(Debug, Clone, Copy, Default)]
struct Bucket {
    head: Option<usize>,
    count: usize,
    x: f64,
    y: f64,
}

#[derive(Debug, Clone)]
struct Node {
    id: u64,
    radius: u16,
    pinned: bool,
    next: Option<usize>,
    degree: usize,
    force: (f64, f64),
    velocity: (f64, f64),
}

/// A node-link layout in the unit square. Call [`Self::step`] from
/// a reducer or worker, then paint the borrowed points and segments.
/// Work per step is linear in nodes and links, with a fixed cap on
/// direct interactions per neighboring grid bucket. All scratch storage
/// is allocated during construction.
#[derive(Debug, Clone)]
pub struct ForceLayout {
    keys: HashMap<u64, usize>,
    nodes: Vec<Node>,
    points: Vec<(f64, f64)>,
    links: Vec<(usize, usize)>,
    segments: Vec<PlotVector>,
    buckets: Vec<Bucket>,
    width: usize,
}

fn valid(x: f64, y: f64) -> bool {
    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
}
impl ForceLayout {
    /// Nodes use coordinates in the unit square. Link pairs refer to
    /// IDs and are treated as undirected springs. Parallel links are
    /// retained. Self-links exert no force. Dot radii carry through to
    /// [`Self::dots`] and affect only rendering.
    pub fn new(
        points: impl IntoIterator<Item = PlotDot>,
        links: impl IntoIterator<Item = (u64, u64)>,
    ) -> Result<Self, ForceError> {
        let mut keys = HashMap::new();
        let mut nodes = Vec::new();
        let mut positions = Vec::new();
        for PlotDot { id, x, y, radius } in points {
            if !valid(x, y) {
                return Err(ForceError::Position(id));
            }
            if keys.insert(id, nodes.len()).is_some() {
                return Err(ForceError::Duplicate(id));
            }
            positions.push((x, y));
            nodes.push(Node {
                id,
                radius,
                pinned: false,
                next: None,
                degree: 0,
                force: (0., 0.),
                velocity: (0., 0.),
            });
        }
        let mut pairs = Vec::new();
        let mut segments = Vec::new();
        for (source, target) in links {
            let &a = keys.get(&source).ok_or(ForceError::Missing(source))?;
            let &b = keys.get(&target).ok_or(ForceError::Missing(target))?;
            pairs.push((a, b));
            segments.push(PlotVector::new(positions[a], positions[b]));
            nodes[a].degree += 1;
            nodes[b].degree += 1;
        }
        let width = ((nodes.len() as f64).sqrt() * 0.5).ceil().max(1.) as usize;
        Ok(Self {
            keys,
            nodes,
            points: positions,
            links: pairs,
            segments,
            buckets: vec![Bucket::default(); width * width],
            width,
        })
    }

    /// A deterministic spiral seed for nodes without a saved position.
    #[must_use]
    pub fn seed(id: u64, index: usize, count: usize) -> PlotDot {
        let angle = index as f64 * 2.399_963_229_728_653;
        let r = 0.46 * ((index as f64 + 0.5) / count.max(1) as f64).min(1.).sqrt();
        let (sin, cos) = angle.sin_cos();
        PlotDot::new(id, 0.5 + r * cos, 0.5 + r * sin, 0)
    }

    /// Current points in input order for [`super::PlotMark::Points`].
    #[must_use]
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }
    /// Project with [`super::DotLayout`] for stable hit targets.
    pub fn dots(&self) -> impl ExactSizeIterator<Item = PlotDot> + '_ {
        self.points
            .iter()
            .zip(&self.nodes)
            .map(|(&(x, y), n)| PlotDot::new(n.id, x, y, n.radius))
    }
    /// Current links for [`super::PlotMark::Segments`] or
    /// [`super::PlotMark::Arrows`].
    #[must_use]
    pub fn segments(&self) -> &[PlotVector] {
        &self.segments
    }
    /// Coordinates of one node for a label.
    #[must_use]
    pub fn position(&self, id: u64) -> Option<(f64, f64)> {
        Some(self.points[*self.keys.get(&id)?])
    }
    /// Move and hold one node, updating its links immediately. Return
    /// false for invalid coordinates or an unknown ID.
    pub fn pin(&mut self, id: u64, x: f64, y: f64) -> bool {
        let Some(&i) = self.keys.get(&id) else {
            return false;
        };
        if !valid(x, y) {
            return false;
        }
        self.points[i] = (x, y);
        self.nodes[i].pinned = true;
        self.nodes[i].velocity = (0., 0.);
        self.refresh();
        true
    }
    /// Whether a node is held in place. Unknown IDs are never pinned.
    #[must_use]
    pub fn is_pinned(&self, id: u64) -> bool {
        self.keys.get(&id).is_some_and(|&i| self.nodes[i].pinned)
    }
    /// Let a pinned node move again.
    pub fn release(&mut self, id: u64) -> bool {
        self.keys
            .get(&id)
            .is_some_and(|&i| std::mem::take(&mut self.nodes[i].pinned))
    }
    fn refresh(&mut self) {
        for (line, &(a, b)) in self.segments.iter_mut().zip(&self.links) {
            *line = PlotVector::new(self.points[a], self.points[b]);
        }
    }

    /// Advance one fixed time step. The return value is the largest
    /// movement of any node, in plot units. Use it to stop scheduling
    /// steps when a layout settles. Pinned nodes still exert forces.
    pub fn step(&mut self) -> f64 {
        let w = self.width;
        let cell = |x: f64| ((x * w as f64) as usize).min(w - 1);
        let span = 1. / w as f64;
        self.buckets.fill(Bucket::default());
        for (i, (node, &(x, y))) in self.nodes.iter_mut().zip(&self.points).enumerate() {
            let b = &mut self.buckets[w * cell(y) + cell(x)];
            b.x += x;
            b.y += y;
            b.count += 1;
            node.next = b.head.replace(i);
            node.force = (0., 0.);
        }
        // Springs. Divide each endpoint's contribution by its degree
        // so hubs remain stable, even in graphs with many parallel links.
        for &(i, j) in &self.links {
            if i == j {
                continue;
            }
            let a = self.points[i];
            let b = self.points[j];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt();
            if len == 0. {
                continue;
            }
            let k = (1. - 0.46 * span / len) * 0.12;
            let (fx, fy) = (dx * k, dy * k);
            let a = &mut self.nodes[i];
            a.force.0 += fx / a.degree as f64;
            a.force.1 += fy / a.degree as f64;
            let b = &mut self.nodes[j];
            b.force.0 -= fx / b.degree as f64;
            b.force.1 -= fy / b.degree as f64;
        }
        for (i, &(x, y)) in self.points.iter().enumerate() {
            if self.nodes[i].pinned {
                continue;
            }
            let (col, row) = (cell(x), cell(y));
            let mut fx = (0.5 - x) * 0.004;
            let mut fy = (0.5 - y) * 0.004;
            let mut repel = |ox: f64, oy: f64, weight: f64, other: usize| {
                let (dx, dy) = (x - ox, y - oy);
                let square = dx * dx + dy * dy;
                if square >= span * span {
                    return;
                }
                if square < 1e-16 {
                    // Give perfectly coincident nodes deterministic but
                    // distinct directions, with no random state.
                    let angle =
                        (i.min(other) as f64 * 0.71 + i.max(other) as f64) * 2.399_963_229_728_653;
                    let (sin, cos) = angle.sin_cos();
                    let d = if i < other { 0.05 * span } else { -0.05 * span };
                    fx += d * cos;
                    fy += d * sin;
                } else {
                    let k = 0.04 * weight * (span / square.sqrt() - 1.);
                    fx += k * dx;
                    fy += k * dy;
                }
            };
            for by in row.saturating_sub(1)..=(row + 1).min(w - 1) {
                for bx in col.saturating_sub(1)..=(col + 1).min(w - 1) {
                    let bucket = self.buckets[w * by + bx];
                    if bucket.count > 16 {
                        // Treat a crowded bucket as one weighted center.
                        // Exclude this node to avoid self-repulsion.
                        let here = by == row && bx == col;
                        let n = (bucket.count - usize::from(here)) as f64;
                        let ox = if here { bucket.x - x } else { bucket.x };
                        let oy = if here { bucket.y - y } else { bucket.y };
                        repel(ox / n, oy / n, n.sqrt(), bucket.head.expect("occupied"));
                    } else {
                        let mut next = bucket.head;
                        while let Some(j) = next {
                            if j != i {
                                repel(self.points[j].0, self.points[j].1, 1., j);
                            }
                            next = self.nodes[j].next;
                        }
                    }
                }
            }
            self.nodes[i].force.0 += fx;
            self.nodes[i].force.1 += fy;
        }

        let mut max: f64 = 0.;
        for (node, point) in self.nodes.iter_mut().zip(&mut self.points) {
            if node.pinned {
                continue;
            }
            let cap = 0.14 * span;
            let v = |old: f64, f: f64| (old * 0.68 + f).clamp(-cap, cap);
            let x = (point.0 + v(node.velocity.0, node.force.0)).clamp(0., 1.);
            let y = (point.1 + v(node.velocity.1, node.force.1)).clamp(0., 1.);
            let (dx, dy) = (x - point.0, y - point.1);
            node.velocity = (dx, dy);
            max = max.max(dx * dx + dy * dy);
            *point = (x, y);
        }
        self.refresh();
        max.sqrt()
    }
}

#[cfg(test)]
#[path = "force_tests.rs"]
mod tests;
