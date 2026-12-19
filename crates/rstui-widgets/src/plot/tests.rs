use super::*;
use rstui_core::{Color, Modifier};
fn layer(mark: PlotMark<'_>) -> PlotLayer<'_> {
    PlotLayer::new(mark, Style::new().fg(Color::Cyan))
}
fn linear() -> Plot<'static> {
    Plot::new(PlotScale::linear(0., 10.), PlotScale::linear(0., 10.)).axes(false)
}

#[test]
fn roundtrip_axes_odd_origins_log_time_and_reversed() {
    for x in [
        PlotScale::linear(-9., 3.),
        PlotScale::log(1e-10, 1e6).unwrap(),
        PlotScale::time(450., 50.),
        PlotScale::categories(9),
        PlotScale::linear(-f64::MAX, f64::MAX),
    ] {
        for y in [PlotScale::linear(3., 3.), PlotScale::log(3e6, 1.).unwrap()] {
            for area in [
                Rect::new(5, 11, 42, 20),
                Rect::new(17, 2, 1, 1),
                Rect::new(65100, 65100, 400, 120),
            ] {
                let plot = Plot::new(x, y).layout(area);
                for p in plot.rect.positions() {
                    let (a, b) = plot.value_at(p).unwrap();
                    assert_eq!(plot.position(a, b), Some(p), "{x:?}, {y:?}, {a} {b}");
                }
                assert_eq!(plot.value_at(Position::new(0, 0)), None);
            }
        }
    }
    assert!(PlotScale::log(0., 1.).is_none());
    assert!(PlotScale::log(1., 1.).is_none());
    assert_eq!(PlotScale::log(1., 100.).unwrap().fraction(0.), None);
    assert_eq!(PlotScale::categories(2).fraction(0.), Some(0.25));
    assert_eq!(PlotScale::time(0., 100.).label(65.).as_str(), "00:01:05");
    assert_eq!(
        PlotScale::linear(0., 2.).color(1., [0, 10, 12], [6, 11, 50]),
        Some(Color::Rgb(3, 11, 31))
    );
    assert_eq!(PlotScale::linear(2., 1.).fraction(f64::NAN), None);
}

#[test]
fn clipped_crossing_segments_gaps_and_interpolated_bands() {
    let r = Rect::new(0, 0, 11, 11);
    let mut b = Buffer::empty(r);
    let p = linear().layout(r);
    p.paint(
        &mut b,
        layer(PlotMark::Line(&[
            (-100., 5.),
            (200., 5.),
            (f64::NAN, 4.),
            (8., 9.),
        ])),
    );
    for pos in r.positions() {
        let visible = pos.y == 5 || pos == Position::new(8, 1);
        assert_eq!(b.get(pos).unwrap().symbol == '•', visible);
    }
    b.reset();
    p.paint(
        &mut b,
        layer(PlotMark::Band(&[
            BandPoint::new(0., 2., 6.),
            BandPoint::new(10., 8., 4.),
        ])),
    );
    let symbol = |x, y| b.get(p.position(x, y).unwrap()).unwrap().symbol;
    assert_eq!(symbol(0., 2.), '░');
    assert_eq!(symbol(5., 5.), '░');
    assert_eq!(symbol(5., 4.), ' ');
    assert_eq!(symbol(5., 6.), ' ');
    assert_eq!(symbol(10., 8.), '░');
    assert_eq!(symbol(10., 3.), ' ');
}

#[test]
fn grid_text_intervals_and_fills_obey_nonzero_origin_and_small_crops() {
    let line = [
        (0., 0.),
        (f64::NAN, 1.),
        (f64::MAX, 0.),
        (-1e10, 8.),
        (2e9, 9.),
        (1., f64::INFINITY),
    ];
    let intervals = [BandPoint::new(0., -20., 2.), BandPoint::new(10., 5., 10.)];
    let ticks = [
        PlotTick::new(0., "long label"),
        PlotTick::new(1., "北"),
        PlotTick::new(10., "10"),
    ];
    let layers = [
        layer(PlotMark::RuleX(0.)),
        layer(PlotMark::RuleY(10.)),
        layer(PlotMark::Bars(&intervals, 2.)),
        layer(PlotMark::Area(&line, 0.)),
        layer(PlotMark::Band(&intervals)),
        layer(PlotMark::Line(&line)),
        layer(PlotMark::ErrorBars(&intervals)),
        layer(PlotMark::Points(&line)),
        layer(PlotMark::Label(9., 2., "abcdefghij")),
        layer(PlotMark::Region([-9., 4.], [6., 30.])),
    ];
    let outer = Rect::new(3, 2, 32, 16);
    let mut b = Buffer::empty(outer);
    for width in 0..=26 {
        for height in 0..=12 {
            let area = Rect::new(6, 4, width, height);
            b.reset();
            Plot::new(PlotScale::linear(0., 10.), PlotScale::linear(0., 10.))
                .ticks(&ticks, &ticks)
                .grid(Style::new())
                .layers(&layers)
                .render(area, &mut b);
            for pos in outer.positions().filter(|p| !area.contains(*p)) {
                assert_eq!(b.get(pos).unwrap(), &rstui_core::Cell::default());
            }
        }
    }
}

#[test]
fn facet_and_inset_rounding_and_ordered_annotations() {
    let r = Rect::new(11, 13, 17, 7);
    let p = linear().layout(r);
    assert!(p.facet(0, 0, 0, 2).is_none());
    for point in r.positions() {
        let mut n = 0;
        for row in 0..3 {
            for col in 0..4 {
                n += usize::from(p.facet(row, col, 3, 4).unwrap().rect.contains(point));
            }
        }
        assert_eq!(n, 1);
    }
    assert_eq!(p.inset([12., 20.], [0., 4.]), None);
    assert_eq!(p.inset([-2., 18.], [13., -4.]), Some(r));
    let mut b = Buffer::empty(r);
    p.paint(&mut b, layer(PlotMark::Line(&[(0., 5.), (10., 5.)])));
    p.paint(
        &mut b,
        PlotLayer::new(
            PlotMark::Region([2., 5.], [0., 10.]),
            Style::new().add_modifier(Modifier::REVERSED),
        ),
    );
    let mid = b.get(p.position(4., 5.).unwrap()).unwrap();
    assert!(mid.style().add_modifier.contains(Modifier::REVERSED));
    assert_eq!(mid.symbol, '•');
    p.paint(&mut b, layer(PlotMark::Label(10., 5., "XY")));
    assert_eq!(b.get(p.position(10., 5.).unwrap()).unwrap().symbol, 'X');
}

#[test]
fn coalesced_ribbons_match_column_interpolation_for_gaps_duplicates_and_reversals() {
    // A deliberately simple reference paints each observation and every
    // interpolated column straight to the output, with no run coalescing.
    let mut seed = 42u32;
    let mut number = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from((seed >> 16) % 101) / 100.
    };
    for i in 0..480 {
        let points: Vec<_> = (0..125)
            .map(|j| {
                let x = match i % 4 {
                    0 => number() * 1.6 - 0.3,
                    1 => f64::from(j) / 124.,
                    2 => 1. - f64::from(j) / 124.,
                    _ => f64::from(j / 8) / 15.,
                };
                let a = if j % 31 == 0 {
                    f64::NAN
                } else {
                    number() * 1.2 - 0.1
                };
                let b = if i % 5 == 0 { 0. } else { number() * 1.2 - 0.1 };
                BandPoint::new(x, a, b)
            })
            .collect();
        let rect = Rect::new(3, 4, 1 + i % 33, 1 + i % 19);
        let plot = PlotArea::new(rect, PlotScale::linear(0., 1.), PlotScale::linear(0., 1.));
        let (mut actual, mut expected) = (Buffer::empty(rect), Buffer::empty(rect));
        let ink = layer(PlotMark::Band(&points));
        plot.paint(&mut actual, ink);
        let mut fill = |x: u16, a: f64, b: f64| {
            if a.max(b) < 0. || a.min(b) > 1. {
                return;
            }
            let row = |y: f64| ((1. - y.clamp(0., 1.)) * f64::from(rect.height - 1)).round() as u16;
            for y in row(a.max(b))..=row(a.min(b)) {
                expected.set_cell(Position::new(rect.x + x, rect.y + y), ink.symbol, ink.style);
            }
        };
        let max = f64::from(rect.width - 1);
        for b in points
            .iter()
            .filter(|p| p.low.is_finite() && (0.0..=1.0).contains(&p.x))
        {
            fill((max * b.x).round() as u16, b.low, b.high);
        }
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if !a.low.is_finite() || !b.low.is_finite() || a.x.max(b.x) < 0. || a.x.min(b.x) > 1. {
                continue;
            }
            let first = (a.x.min(b.x).max(0.) * max).round() as u16;
            let last = (a.x.max(b.x).min(1.) * max).round() as u16;
            if a.x == b.x {
                fill(
                    first,
                    a.low.min(a.high).min(b.low.min(b.high)),
                    a.low.max(a.high).max(b.low.max(b.high)),
                );
            } else {
                for x in first..=last {
                    let u = if max == 0. { 0.5 } else { f64::from(x) / max };
                    let t = ((u - a.x) / (b.x - a.x)).clamp(0., 1.);
                    fill(
                        x,
                        a.low * (1. - t) + b.low * t,
                        a.high * (1. - t) + b.high * t,
                    );
                }
            }
        }
        assert_eq!(actual.cells(), expected.cells(), "case {i}");
    }
}

#[test]
fn signed_stacks_normalize_per_side_and_reject_partial_results() {
    let a = [(1., 3.), (2., -4.), (3., 0.)];
    let b = [(1., 1.), (2., -1.), (3., 3.)];
    let c = [(1., -1.), (2., 11.), (3., 0.)];
    let mut stack = AreaStack::default();
    stack.update(&[&a, &b, &c], AreaMode::Value).unwrap();
    assert_eq!(stack.bounds(), [-5., 11.]);
    assert_eq!(stack.band(1).unwrap()[0], BandPoint::new(1., 3., 4.));
    stack.update(&[&a, &b, &c], AreaMode::Percent).unwrap();
    assert_eq!(stack.bounds(), [-100., 100.]);
    assert_eq!(stack.band(1).unwrap()[1], BandPoint::new(2., -100., -80.));
    assert_eq!(stack.band(0).unwrap()[2], BandPoint::new(3., 0., 0.));
    let saved = stack.band(0).unwrap().to_vec();
    assert_eq!(
        stack.update(&[&a, &b[..2]], AreaMode::Value),
        Err(StackError::Alignment)
    );
    assert_eq!(
        stack.update(&[&[(2., 1.), (2., 1.)]], AreaMode::Value),
        Err(StackError::Alignment)
    );
    assert_eq!(
        stack.update(&[&[(1., f64::MAX)], &[(1., f64::MAX)]], AreaMode::Value),
        Err(StackError::NonFinite)
    );
    assert_eq!(stack.band(0), Some(saved.as_slice()));
}

#[test]
fn stable_trend_with_large_timestamps_and_missing_observations() {
    let base = 1_800_000_000.;
    let fit = TrendLine::fit(&[
        (base, 3.),
        (base + 2., 7.),
        (f64::NAN, 9.),
        (base + 4., 11.),
    ])
    .unwrap();
    assert_eq!(fit.slope(), 2.);
    assert_eq!(fit.predict(base + 5.), 13.);
    assert_eq!(fit.points(), &[(base, 3.), (base + 4., 11.)]);
    assert!(TrendLine::fit(&[(base, 1.), (base, 2.)]).is_none());
}
