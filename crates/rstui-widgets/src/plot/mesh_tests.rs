use super::super::{PlotLayer, PlotMark, PlotScale};
use super::*;
use rstui_core::Rect;
use std::collections::HashSet;

fn view(w: u16, h: u16) -> PlotArea {
    PlotArea::new(
        Rect::new(7, 2, w, h),
        PlotScale::linear(0., f64::from(w.saturating_sub(1))),
        PlotScale::linear(f64::from(h.saturating_sub(1)), 0.),
    )
}
fn sample(id: u64, x: u16, y: u16) -> PlotDot {
    PlotDot::new(id, x.into(), y.into(), 0)
}
fn observations(count: usize, seed: u64, w: u16, h: u16) -> impl Iterator<Item = PlotDot> {
    let mut v = seed;
    let mut next = move |n: u16| {
        v = v
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((v >> 32) % u64::from(n)) as u16
    };
    (0..count).map(move |i| sample(i as u64, next(w), next(h)))
}

#[test]
fn distance_transform_agrees_with_brute_force_including_ties() {
    let mut mesh = PlotMesh::default();
    for (w, h) in [(1, 1), (1, 32), (32, 1), (10, 15), (47, 27)] {
        let plot = view(w, h);
        for n in 0..48 {
            let dots: Vec<_> = observations(n, n as u64, w, h).collect();
            mesh.prepare(plot, dots.iter().copied());
            let points: Vec<_> = dots
                .iter()
                .map(|d| plot.position(d.x, d.y).unwrap())
                .collect();
            for y in plot.rect.y..plot.rect.bottom() {
                for x in plot.rect.x..plot.rect.right() {
                    let p = Position::new(x, y);
                    let expected = points
                        .iter()
                        .enumerate()
                        .min_by_key(|(i, q)| {
                            let dx = i64::from(x.abs_diff(q.x));
                            let dy = i64::from(y.abs_diff(q.y));
                            (dx * dx + 4 * dy * dy, q.y, q.x, *i)
                        })
                        .map(|(i, _)| i);
                    assert_eq!(mesh.nearest_index(p), expected);
                    let right = x + 1 < plot.rect.right()
                        && mesh.nearest_index(Position::new(x + 1, y)) != expected;
                    let down = y + 1 < plot.rect.bottom()
                        && mesh.nearest_index(Position::new(x, y + 1)) != expected;
                    assert_eq!(mesh.borders.hit_test(p), (right || down).then_some(0));
                    assert_eq!(mesh.nearest(p), expected.map(|i| i as u64));
                }
            }
            assert_eq!(mesh.nearest(Position::new(6, 2)), None);
        }
    }
}

fn validate(mesh: &PlotMesh) {
    let n = mesh.len();
    let faces = mesh.triangles.len();
    let edge_set: HashSet<_> = mesh.edges.iter().copied().collect();
    assert_eq!(edge_set.len(), mesh.edges.len());
    assert_eq!(edge_set.len() + usize::from(n > 0), n + faces);
    if faces == 0 {
        assert!(mesh.sites.windows(3).all(|s| orient(s[0], s[1], s[2]) == 0));
        return;
    }
    assert_eq!(mesh.faces.len(), 3 * faces);
    assert_eq!(
        mesh.lower.len() + mesh.upper.len() - 2,
        2 * edge_set.len() - 3 * faces
    );
    for &[i, j, k] in &mesh.triangles {
        let [a, b, c] = [i, j, k].map(|v| mesh.sites[v]);
        assert!(orient(a, b, c) > 0);
        for [u, v, w] in [[i, j, k], [j, k, i], [k, i, j]] {
            assert!(edge_set.contains(&[u.min(v), u.max(v)]));
            assert_eq!(mesh.faces.get(&(u, v)), Some(&w));
        }
        // Independent floating circumcenter, cross-checked against all
        // original sites in these small generated coordinate ranges.
        let pair = |s: Site| {
            let (x, y) = delta(s, a);
            (x as f64, y as f64)
        };
        let (bx, by) = pair(b);
        let (cx, cy) = pair(c);
        let d = 2. * (bx * cy - by * cx);
        let x = ((bx * bx + by * by) * cy - (cx * cx + cy * cy) * by) / d;
        let y = ((cx * cx + cy * cy) * bx - (bx * bx + by * by) * cx) / d;
        let r = x * x + y * y;
        for &p in &mesh.sites {
            let (px, py) = pair(p);
            assert!(
                (px - x).powi(2) + (py - y).powi(2) >= r - (1. + r) * 1e-9,
                "nonempty circle in {i}, {j}, {k} containing {p:?}"
            );
        }
    }
}

#[test]
fn generated_triangulations_cover_the_hull_and_have_empty_circumcircles() {
    let mut mesh = PlotMesh::default();
    for i in 0..500 {
        let (w, h) = match i % 4 {
            0 => (40, 20),
            1 => (3, 40),
            2 => (30, 2),
            _ => (8, 8),
        };
        mesh.prepare(view(w, h), observations(i % 80, i as u64 + 20, w, h));
        mesh.triangulate();
        validate(&mesh);
    }
    let plot = view(21, 12);
    let points = (0..252).map(|i| sample(i, (i % 21) as u16, (i / 21) as u16));
    mesh.prepare(plot, points.clone());
    mesh.triangulate();
    validate(&mesh);
    let first: Vec<_> = mesh.edges().collect();
    assert_eq!(mesh.triangles().len(), 2 * 20 * 11);
    mesh.prepare(plot, points.rev());
    mesh.triangulate();
    assert!(mesh.edges().eq(first));
}

#[test]
fn coincident_and_collinear_samples_are_selectable_and_do_not_leave_stale_edges() {
    let plot = view(21, 21);
    let mut mesh = PlotMesh::default();
    let dots = [
        sample(1, 15, 15),
        sample(2, 10, 10),
        sample(3, 15, 15),
        sample(4, 5, 5),
        sample(5, 40, 40),
    ];
    mesh.prepare(plot, dots);
    mesh.triangulate();
    assert_eq!(mesh.len(), 3);
    assert!(mesh.edges().eq([[4, 2], [2, 1]]));
    assert_eq!(mesh.nearest(Position::new(22, 17)), Some(1));
    assert_eq!(mesh.nearest_index(Position::new(22, 17)), Some(0));
    assert_eq!(mesh.triangles().len(), 0);
    let mut buf = Buffer::empty(plot.rect);
    let mut draw = |mark, ch| plot.paint(&mut buf, PlotLayer::new(mark, Style::new()).symbol(ch));
    draw(PlotMark::Voronoi(&mesh), '|');
    draw(PlotMark::Delaunay(&mesh), 'x');
    assert_eq!(buf.get(Position::new(19, 14)).unwrap().symbol, 'x');
    assert!(!mesh.borders.runs().is_empty());
    mesh.prepare(plot, []);
    mesh.triangulate();
    assert!(
        mesh.edges().len() == 0 && mesh.borders.runs().is_empty() && mesh.lines.runs().is_empty()
    );
    assert_eq!(mesh.nearest(Position::new(22, 17)), None);
}

#[test]
fn one_pass_and_two_pass_regions_choose_identical_ids() {
    for (w, h) in [(400, 120), (73, 24), (50, 1), (1, 50), (92, 75)] {
        let plot = view(w, h);
        let mut mesh = PlotMesh::default();
        for seed in 1..=12 {
            mesh.prepare(
                plot,
                observations(usize::from(w) * seed / 6 + 1, seed as u64, w, h),
            );
            mesh.sparse_owners(plot.rect);
            let sparse = mesh.owners.clone();
            let mut expected = RegionMap::default();
            let rect = plot.rect;
            expected.prepare(rect, |p| {
                let owner = mesh.nearest_index(p);
                let right = p.x + 1 < rect.right()
                    && mesh.nearest_index(Position::new(p.x + 1, p.y)) != owner;
                let down = p.y + 1 < rect.bottom()
                    && mesh.nearest_index(Position::new(p.x, p.y + 1)) != owner;
                (right || down).then_some(0)
            });
            assert_eq!(
                mesh.borders.runs(),
                expected.runs(),
                "outlines for {w}x{h}, sequence {seed}"
            );
            mesh.owners.fill(NONE);
            mesh.dense_owners(plot);
            assert!(
                mesh.owners == sparse,
                "different owners for {w}x{h}, sequence {seed}"
            );
        }
    }
}

#[test]
fn sparse_and_dense_match_at_large_coordinates_and_after_resize() {
    let mut mesh = PlotMesh::default();
    for (w, h) in [
        (u16::MAX, 24),
        (24, u16::MAX),
        (400, 119),
        (119, 400),
        (24, 24),
    ] {
        let mut plot = view(w, h);
        plot.rect = Rect::new(u16::MAX - w, u16::MAX - h, w, h);
        // Repeated columns and rows, both vertical extremes and a duplicate
        // at the origin. Check the full raster without a large brute-force scan.
        let dots = (0..4)
            .flat_map(|i| {
                (0..5).map(move |j| {
                    sample(
                        5 * i + j,
                        (u32::from(w - 1) * i as u32 / 3) as u16,
                        (u32::from(h - 1) * j as u32 / 4) as u16,
                    )
                })
            })
            .chain([sample(99, 0, 0)]);
        mesh.prepare(plot, dots);
        assert_eq!(mesh.len(), 20);
        assert_eq!(mesh.nearest(plot.position(0., 0.).unwrap()), Some(0));
        let expected = mesh.owners.clone();
        mesh.owners.fill(NONE);
        mesh.dense_owners(plot);
        assert!(
            mesh.owners == expected,
            "different nearest sites on {w}x{h}"
        );
    }
}
