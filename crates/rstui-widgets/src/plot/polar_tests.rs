use super::*;
use rstui_core::{Buffer, Modifier, Position, Rect, Style, Widget};

fn compass() -> PolarPlot<'static> {
    PolarPlot::new(PlotScale::linear(0., 360.), PlotScale::linear(0., 100.))
}
const AREA: Rect = Rect::new(3, 5, 81, 41);
#[test]
fn cardinal_axes_round_trip_at_a_nonzero_origin() {
    let plot = compass().layout(AREA);
    for (angle, x, y) in [(0., 43, 5), (90., 83, 25), (180., 43, 45), (270., 3, 25)] {
        let p = Position::new(x, y);
        assert_eq!(plot.position(angle, 100.), Some(p));
        assert_eq!(plot.value_at(p), Some((angle, 100.)));
    }
    assert_eq!(plot.value_at(Position::new(43, 25)), Some((0., 0.)));
    assert_eq!(plot.value_at(Position::new(3, 5)), None);
    assert_eq!(plot.position(102., f64::NAN), None);
    assert_eq!(plot.position(361., 50.), None);
    assert_eq!(compass().layout(Rect::ZERO).position(10., 1.), None);
    let plot = compass().sweep(0.25, -0.5).hole(0.5).layout(AREA);
    assert_eq!(plot.value_at(Position::new(43, 25)), None);
    assert_eq!(plot.value_at(Position::new(43, 45)), None);
    assert_eq!(plot.value_at(Position::new(43, 5)), Some((180., 100.)));
    assert_eq!(plot.value_at(Position::new(63, 25)), Some((0., 0.)));
    assert_eq!(plot.value_at(Position::new(3, 25)), Some((360., 100.)));
    assert_eq!(plot.position(360., 100.), Some(Position::new(3, 25)));
}

fn branches() -> [SunNode; 5] {
    let n = |id, depth, weight, glyph| SunNode::new(id, depth, weight, Style::new()).symbol(glyph);
    [
        n(2, 0, 1, 'A'),
        n(4, 1, 3, 'a'),
        n(5, 1, 0, 'x'),
        n(6, 0, 0, 'B'),
        n(7, 1, 4, 'b'),
    ]
}

#[test]
fn radial_ranges_leave_own_contribution_empty_on_outer_rings() {
    let mut tree = Sunburst::default();
    let area = compass().layout(AREA);
    tree.prepare(area, branches(), None).unwrap();
    assert_eq!(tree.total(2), Some(4));
    assert_eq!(tree.parent(4), Some(2));
    assert_eq!(tree.hit_test(Position::new(43, 25)), Some(2));
    assert_eq!(tree.hit_test(Position::new(83, 25)), Some(4));
    assert_eq!(tree.hit_test(Position::new(44, 44)), None);
    assert_eq!(tree.hit_test(Position::new(43, 45)), Some(7));
    assert_eq!(tree.hit_test(Position::new(32, 25)), Some(6));
    tree.prepare(area, branches(), Some(2)).unwrap();
    assert_eq!(tree.hit_test(Position::new(32, 25)), Some(2));
    assert_eq!(tree.total(7), Some(4));
    assert_eq!(tree.hit_test(Position::new(43, 45)), Some(4));
    tree.prepare(area, branches(), Some(5)).unwrap();
    assert_eq!(tree.hit_test(Position::new(43, 25)), None);
    assert_eq!(tree.total(5), Some(0));
}

#[test]
fn hit_test_matches_cells_across_sweeps_and_sizes() {
    let mut tree = Sunburst::default();
    for (a, b) in [(0., 1.), (-0.2, -0.66), (0.8, 0.4)] {
        let plot = compass().sweep(a, b).hole(0.15);
        for h in 0..24 {
            let rect = Rect::new(23, 17, h * 3, h);
            tree.prepare(plot.layout(rect), branches(), None).unwrap();
            let mut buf = Buffer::empty(rect);
            let layers = [PolarLayer::new(
                PolarMark::Sunburst(&tree, Some(4)),
                Style::new().add_modifier(Modifier::REVERSED),
            )];
            plot.layers(&layers).render(rect, &mut buf);
            for y in rect.y..rect.bottom() {
                for x in rect.x..rect.right() {
                    let p = Position::new(x, y);
                    let node = tree.hit_test(p);
                    let expected = branches()
                        .into_iter()
                        .find(|n| Some(n.id) == node)
                        .map_or(' ', |n| n.symbol);
                    let cell = buf.get(p).unwrap();
                    assert_eq!(cell.symbol, expected);
                    assert_eq!(cell.modifier.contains(Modifier::REVERSED), node == Some(4));
                }
            }
            let mut other = Buffer::empty(rect);
            compass().layers(&layers).render(rect, &mut other);
            assert_eq!(other, Buffer::empty(rect));
        }
    }
}

#[test]
fn invalid_hierarchies_clear_the_layout_and_deep_ones_do_not_recurse() {
    let mut tree = Sunburst::default();
    let plot = compass().layout(AREA);
    let rows = branches();
    tree.prepare(plot, rows, None).unwrap();
    assert_eq!(
        tree.prepare(plot, [rows[0], rows[0]], None),
        Err(SunError::Duplicate(2))
    );
    assert_eq!(tree.hit_test(Position::new(43, 25)), None);
    assert_eq!(tree.total(2), None);
    assert_eq!(tree.prepare(plot, [rows[1]], None), Err(SunError::Depth(4)));
    assert_eq!(tree.prepare(plot, rows, Some(0)), Err(SunError::Missing(0)));
    let chain = (0..100_000).map(|i| SunNode::new(i as u64, i, u64::MAX, Style::new()));
    tree.prepare(plot, chain, None).unwrap();
    assert_eq!(tree.total(0), Some(100_000 * u128::from(u64::MAX)));
    assert_eq!(tree.parent(99_999), Some(99_998));
}

#[test]
fn layers_project_labels_onto_spokes_and_break_at_invalid_values() {
    let points = [(90., 50.), (100., f64::NAN), (270., 50.)];
    let layer = |m| PolarLayer::new(m, Style::new());
    let layers = [
        layer(PolarMark::Arc([0., 90.], 100.)).symbol('x'),
        layer(PolarMark::Spokes(&points, 100.)).symbol('-'),
        layer(PolarMark::Line(&points)).symbol('+'),
        layer(PolarMark::Points(&points[..1])).symbol('@'),
        layer(PolarMark::Label(180., 100., "south")),
    ];
    let mut buf = Buffer::empty(AREA);
    compass().layers(&layers).render(AREA, &mut buf);
    let at = |x, y| buf.get(Position::new(x, y)).unwrap().symbol;
    assert_eq!(at(63, 25), '@');
    assert_eq!(at(23, 25), '+');
    assert_eq!(at(43, 25), ' ');
    assert_eq!(at(73, 25), '-');
    assert_eq!(at(43, 5), 'x');
    assert_eq!(at(43, 45), 'u');
}
