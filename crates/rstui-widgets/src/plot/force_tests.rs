use super::*;

#[test]
fn deterministic_bounded_relaxation_handles_identical_positions() {
    let nodes = (0..2000).map(|i| PlotDot::new(i, 0.5, 0.5, 0));
    let graph = ForceLayout::new(nodes, (1..2000).map(|i| (i - 1, i))).unwrap();
    let mut first = graph.clone();
    let mut second = graph;
    for _ in 0..25 {
        assert_eq!(first.step(), second.step());
        assert!(first.points().iter().all(|&(x, y)| valid(x, y)));
    }
    assert_eq!(first.points(), second.points());
    let distinct: std::collections::HashSet<_> = first
        .points()
        .iter()
        .map(|&(x, y)| (x.to_bits(), y.to_bits()))
        .collect();
    assert!(distinct.len() > 1900);
}

#[test]
fn pin_updates_links_and_cannot_be_overridden_until_release() {
    let nodes = (0..30).map(|i| ForceLayout::seed(i, i as usize, 30));
    let mut graph = ForceLayout::new(nodes, (1..30).map(|i| (0, i))).unwrap();
    assert!(!graph.pin(99, 0.1, 0.1));
    assert!(!graph.pin(0, 1.1, 0.1));
    assert!(graph.pin(0, 0.2, 0.8));
    for _ in 0..100 {
        assert_eq!(graph.position(0), Some((0.2, 0.8)));
        for (i, line) in graph.segments().iter().enumerate() {
            assert_eq!(line.start, (0.2, 0.8));
            assert_eq!(line.end, graph.points()[i + 1]);
        }
        graph.step();
    }
    assert!(graph.release(0));
    assert!(!graph.release(0));
    graph.step();
    assert_ne!(graph.position(0), Some((0.2, 0.8)));
    assert_eq!(graph.dots().count(), 30);
}

#[test]
fn validates_graph_before_simulation() {
    let n = PlotDot::new(2, 1., 0., 0);
    assert_eq!(
        ForceLayout::new([n, n], []).unwrap_err(),
        ForceError::Duplicate(2)
    );
    assert_eq!(
        ForceLayout::new([n], [(2, 0)]).unwrap_err(),
        ForceError::Missing(0)
    );
    assert_eq!(
        ForceLayout::new([PlotDot { y: f64::NAN, ..n }], []).unwrap_err(),
        ForceError::Position(2)
    );
    assert_eq!(ForceLayout::new([], []).unwrap().step(), 0.);
    let mut graph = ForceLayout::new([n], [(2, 2)]).unwrap();
    for _ in 0..2000 {
        graph.step();
    }
    let (x, y) = graph.position(2).unwrap();
    assert!((x - 0.5).abs() < 1e-8 && (y - 0.5).abs() < 1e-8);
    assert!(graph.step() < 1e-8);
}
