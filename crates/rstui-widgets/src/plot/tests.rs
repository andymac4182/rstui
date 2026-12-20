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
fn nonfinite_samples_break_paths_on_every_scale() {
    for axis in [
        PlotScale::linear(0., 1.),
        PlotScale::linear(f64::MAX, -f64::MAX),
        PlotScale::log(0.1, 10.).unwrap(),
        PlotScale::time(10., 0.),
        PlotScale::categories(17),
    ] {
        for sample in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(axis.project(sample), None);
        }
    }
    assert_eq!(
        PlotScale::linear(0., f64::MIN_POSITIVE).project(f64::MAX),
        None
    );
    assert_eq!(PlotScale::log(1., 10.).unwrap().project(-1.), None);
}

#[test]
fn same_column_crossings_keep_interpolated_rows_and_blank_gaps() {
    let rect = Rect::new(10, 4, 3, 11);
    let plot = PlotArea::new(rect, PlotScale::linear(0., 1.), PlotScale::linear(1., 0.));
    let left = BandPoint::new(0.4, 0., 0.2);
    let right = BandPoint::new(0.6, 0.8, 1.);
    for endpoints in [[left, right], [right, left]] {
        let mut actual = Buffer::empty(Rect::new(11, 5, 1, 9));
        plot.paint(&mut actual, layer(PlotMark::Band(&endpoints)));
        for pos in actual.area().positions() {
            let offset = pos.y - rect.y;
            assert_eq!(
                actual.get(pos).unwrap().symbol != ' ',
                matches!(offset, 1..=2 | 4..=6 | 8..=9),
                "{pos:?}"
            );
        }
    }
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

#[test]
fn rolling_extrema_keys_and_nearest_match_a_linear_scan_after_wrap() {
    use std::collections::VecDeque;
    let mut seed = 89_u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize
    };
    for cap in [1, 2, 3, 7, 10, 17, 32, 91, 127, 256] {
        let mut data = TimeSeries::new(cap.try_into().unwrap());
        let mut rows = VecDeque::new();
        for i in 0..1_200 {
            let v = PlotSample::new(i * 3, (i / 3) as f64, (random() % 37) as f64);
            let old = if rows.len() == cap {
                rows.pop_front()
            } else {
                None
            };
            assert_eq!(data.push(v), Ok(old));
            rows.push_back(v);
            assert_eq!(data.push(v), Err(SampleError::Order));
            assert_eq!(data.get(0), rows.front().copied());
            assert_eq!(data.last(), Some(v));
            assert_eq!(data.extrema(0..data.len() + 1), None);
            if let Some(evicted) = old {
                assert_eq!(data.row(evicted.id), None);
            }
            let x = v.x - (random() % (cap + 1)) as f64 * 0.5 + 1.;
            let reference = rows
                .iter()
                .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()));
            assert_eq!(data.nearest(x), reference.copied());
            for _ in 0..4 {
                let a = random() % rows.len();
                let b = random() % rows.len();
                let range = a.min(b)..a.max(b) + 1;
                let min = rows
                    .range(range.clone())
                    .min_by(|a, b| a.y.total_cmp(&b.y))
                    .unwrap();
                let max = rows
                    .range(range.clone())
                    .min_by(|a, b| b.y.total_cmp(&a.y))
                    .unwrap();
                assert_eq!(data.extrema(range), Some((*min, *max)));
                assert_eq!(data.row(rows[a].id), Some(a));
            }
        }
        data.clear();
        assert!(data.is_empty());
        assert_eq!(
            data.push(PlotSample::new(0, 1., f64::NAN)),
            Err(SampleError::Invalid)
        );
        assert_eq!(data.push(PlotSample::new(0, 1., 1.)), Ok(None));
    }
}

#[test]
fn resampling_keeps_each_pixels_boundaries_and_spikes_on_log_reversed_and_linear_axes() {
    let mut data = TimeSeries::new(10_003.try_into().unwrap());
    for i in 0..15_000 {
        data.push(PlotSample::new(i, (i / 3) as f64, (i * 3943 % 1001) as f64))
            .unwrap();
    }
    let mut line = SampledLine::new(400);
    for scale in [
        PlotScale::linear(1830., 4909.),
        PlotScale::linear(4924., 1830.),
        PlotScale::log(1897., 4512.).unwrap(),
    ] {
        for w in [1, 2, 3, 7, 23, 100, 400] {
            line.update(&data, scale, w);
            assert!(line.ids().len() <= 4 * w as usize + 2);
            assert!(line.ids().windows(2).all(|pair| pair[0] < pair[1]));
            let position =
                PlotArea::new(Rect::new(0, 0, w, 3), scale, PlotScale::linear(0., 1000.));
            let mut columns = vec![Vec::new(); w as usize];
            for i in 0..data.len() {
                let s = data.get(i).unwrap();
                if let Some(x) = position.column(s.x) {
                    columns[x as usize].push(s);
                }
            }
            for samples in columns.iter().filter(|v| !v.is_empty()) {
                let min = samples.iter().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
                let max = samples.iter().min_by(|a, b| b.y.total_cmp(&a.y)).unwrap();
                for sample in [samples.first().unwrap(), samples.last().unwrap(), min, max] {
                    let i = line.ids().binary_search(&sample.id).unwrap();
                    assert_eq!(line.points()[i], (sample.x, sample.y));
                }
            }
        }
    }
    line.update(&data, PlotScale::linear(2001.1, 2001.9), 30);
    assert_eq!(line.points().len(), 2);
    line.update(&data, PlotScale::linear(0., 10.), 30);
    assert!(line.points().is_empty());
    line.update(&data, PlotScale::linear(2000., 3000.), 0);
    assert!(line.ids().is_empty());
}

#[test]
fn cursor_brush_and_pin_follow_ids_through_evictions() {
    use rstui_core::{KeyCode, KeyEvent, KeyModifiers};
    let mut data = TimeSeries::new(10.try_into().unwrap());
    let mut cursor = PlotCursor::new(6.try_into().unwrap());
    let add = |data: &mut TimeSeries, i: u64| {
        data.push(PlotSample::new(i * 2, i as f64, (i % 7) as f64))
            .unwrap()
    };
    assert!(cursor.scale(&data).is_none());
    for i in 0..10 {
        add(&mut data, i);
    }
    assert_eq!(cursor.window(&data), 4..10);
    cursor.step(&data, -3, false);
    cursor.toggle_pin(&data);
    assert_eq!(cursor.pinned(&data).unwrap().id, 12);
    for i in 10..14 {
        add(&mut data, i);
    }
    assert_eq!(cursor.window(&data), 0..6);
    assert_eq!(cursor.row(&data), Some(2));
    assert_eq!(cursor.selected(&data).unwrap().id, 12);
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT);
    assert!(cursor.key(&data, right));
    assert!(cursor.key(&data, right));
    assert_eq!(cursor.brush(&data), Some(2..5));
    assert!(cursor.zoom_brush(&data));
    assert_eq!(cursor.window(&data), 2..5);
    cursor.pan(&data, 3);
    assert_eq!(cursor.window(&data), 5..8);
    assert_eq!(cursor.row(&data), Some(7));
    cursor.step(&data, -4, true);
    assert_eq!(cursor.brush(&data), Some(3..8));
    for i in 14..18 {
        add(&mut data, i);
    }
    assert_eq!(cursor.pinned(&data), None);
    assert_eq!(cursor.brush(&data), None);
    assert_eq!(cursor.row(&data), Some(0));
    cursor.follow();
    assert_eq!(cursor.window(&data), 7..10);
    assert_eq!(cursor.selected(&data).unwrap().id, 34);
}

#[test]
fn duplicate_timestamps_do_not_extend_a_brush_past_selected_rows() {
    let mut data = TimeSeries::new(100.try_into().unwrap());
    for i in 0..100 {
        data.push(PlotSample::new(i, 5., i as f64)).unwrap();
    }
    let mut cursor = PlotCursor::new(10.try_into().unwrap());
    cursor.select(&data, 93, false);
    cursor.select(&data, 96, true);
    assert!(cursor.zoom_brush(&data));
    let mut line = SampledLine::default();
    let scale = cursor.scale(&data).unwrap();
    line.update_rows(&data, cursor.window(&data), scale, 400);
    assert_eq!(line.ids(), [93, 94, 95, 96]);
    let area = PlotArea::new(Rect::new(4, 2, 21, 8), scale, PlotScale::linear(0., 100.));
    assert!(cursor.point(&data, area, Position::new(14, 5), false));
    assert_eq!(cursor.selected(&data).unwrap().id, 93);
    assert!(!cursor.point(&data, area, Position::new(0, 0), false));
}

#[test]
fn legend_places_popups_and_hits_only_retained_visible_series() {
    use rstui_core::{KeyCode, KeyEvent, KeyEventKind};
    let items: Vec<_> = (0..10_000)
        .map(|i| {
            LegendItem::new(i * 2, "Load", Style::new())
                .visible(i != 9_999)
                .value("96%")
        })
        .collect();
    let legend = PlotLegend::new(&items).window(0, Some(9_999));
    let area = Rect::new(8, 11, 20, 3);
    assert_eq!(legend.offset(area), 9_997);
    assert_eq!(
        legend.hit_test(area, Position::new(8, 13)),
        Some(LegendAction::Toggle(19_998))
    );
    assert_eq!(
        legend.key(KeyEvent::from_code(KeyCode::Enter)),
        Some(LegendAction::Isolate(19_998))
    );
    let mut repeat = KeyEvent::char(' ');
    repeat.kind = KeyEventKind::Repeat;
    assert_eq!(legend.key(repeat), None);
    let mut b = Buffer::empty(area);
    legend.render(area, &mut b);
    assert_eq!(b.get(Position::new(8, 13)).unwrap().symbol, '○');
    assert_eq!(b.get(Position::new(27, 13)).unwrap().symbol, '%');
    for pos in area.positions() {
        let popup = legend.placement(area, pos, 12);
        assert_eq!(popup.intersection(area), popup);
        assert!(!popup.contains(pos));
        assert!(!popup.is_empty());
    }
}

#[test]
fn moving_bucket_boundaries_match_scanning_after_gaps_and_domain_changes() {
    let mut series = TimeSeries::new(521.try_into().unwrap());
    let mut line = SampledLine::new(50);
    let mut x = -1000_f64;
    let mut samples = std::collections::VecDeque::new();
    for id in 1u64..=3000 {
        x += match id {
            1..=800 => 1.,
            801..=1200 => (id * 529 % 23) as f64 / 7.,
            1201..=1900 => 2.,
            1901 => x.ceil() - x,
            _ => 3.,
        };
        let v = PlotSample::new(id, x, (id * 3123 % 107) as f64);
        series.push(v).unwrap();
        samples.push_back(v);
        if samples.len() > series.capacity() {
            samples.pop_front();
        }
        if id < 521 {
            continue;
        }
        let width = if id % 20 == 0 { 47 } else { 17 };
        let (a, b) = (samples[71].x, x);
        let axis = if id % 37 == 0 {
            PlotScale::linear(b, a)
        } else {
            PlotScale::linear(a, b)
        };
        let rect = PlotArea::new(Rect::new(0, 0, width, 3), axis, PlotScale::linear(0., 1.));
        line.update_rows(&series, 71..series.len(), axis, width);
        let mut expected = Vec::new();
        let mut first = 71;
        while first < samples.len() {
            let col = rect.column(samples[first].x);
            let mut end = first + 1;
            while end < samples.len() && rect.column(samples[end].x) == col {
                end += 1;
            }
            if end - first <= 4 {
                expected.extend(samples.range(first..end).map(|v| v.id));
            } else {
                let min = samples
                    .range(first..end)
                    .min_by_key(|s| s.y as i64)
                    .unwrap()
                    .id;
                let max = samples
                    .range(first..end)
                    .min_by_key(|s| -(s.y as i64))
                    .unwrap()
                    .id;
                expected.extend([
                    samples[first].id,
                    min.min(max),
                    min.max(max),
                    samples[end - 1].id,
                ]);
                expected.dedup();
            }
            first = end;
        }
        assert_eq!(line.ids(), &expected, "observation {id}");
    }
}

#[test]
fn swarms_hit_the_displayed_key_even_after_reordering_and_clipping() {
    let mut layout = DotLayout::default();
    for mode in [Dodge::Overlay, Dodge::Horizontal, Dodge::Vertical] {
        let area = Rect::new(9, 4, 11, 9);
        let plot = linear().layout(area);
        layout.prepare(plot, (0..15).map(|i| PlotDot::new(i, 5., 5., 0)), mode);
        match mode {
            Dodge::Overlay => {
                assert_eq!(layout.placed(), 15);
                assert_eq!(layout.hit_test(plot.position(5., 5.).unwrap()), Some(14));
            }
            Dodge::Horizontal => assert_eq!((layout.placed(), layout.crowded()), (11, 4)),
            Dodge::Vertical => assert_eq!((layout.placed(), layout.crowded()), (9, 6)),
        }
        let mut b = Buffer::empty(area);
        plot.paint(&mut b, layer(PlotMark::Dots(&layout)));
        for p in area.positions() {
            assert_eq!(
                layout.hit_test(p).is_some(),
                b.get(p).unwrap().symbol == '█'
            );
        }
        let crop = Rect::new(10, 5, 6, 3);
        b.reset();
        linear()
            .layout(crop)
            .paint(&mut b, layer(PlotMark::Dots(&layout)));
        assert!(b.cells().iter().all(|c| c.symbol == ' '));
    }
    let area = Rect::new(65000, 65000, 36, 18);
    let plot = linear().layout(area);
    for r in [0, 1, 2, 5, 18, u16::MAX] {
        layout.prepare(
            plot,
            [
                PlotDot::new(2, 0., 10., r),
                PlotDot::new(5, f64::NAN, 0., 1),
            ],
            Dodge::Overlay,
        );
        assert_eq!(layout.placed(), 1);
        for p in area.positions() {
            let d = u32::from(p.x - area.x).pow(2) + 4 * u32::from(p.y - area.y).pow(2);
            assert_eq!(layout.hit_test(p), (d <= u32::from(r).pow(2)).then_some(2));
        }
    }
}

#[test]
fn directional_segments_clip_heads_and_preserve_the_tail() {
    let area = Rect::new(5, 1, 11, 11);
    let plot = linear().layout(area);
    let mut b = Buffer::empty(area);
    let vectors = [
        PlotVector::new((-10., 2.), (10., 2.)),
        PlotVector::offset((3., 3.), (0., 6.)),
        PlotVector::new((8., 6.), (15., 6.)),
    ];
    plot.paint(&mut b, layer(PlotMark::Arrows(&vectors)));
    let glyph = |x, y| b.get(plot.position(x, y).unwrap()).unwrap().symbol;
    assert_eq!(glyph(0., 2.), '·');
    assert_eq!(glyph(10., 2.), '→');
    assert_eq!(glyph(3., 9.), '↑');
    assert_eq!(glyph(10., 6.), '·');
    b.reset();
    plot.paint(
        &mut b,
        layer(PlotMark::Ridge(&[(0., 0.), (5., 1.), (10., 0.)], 3., 5.)),
    );
    assert_eq!(b.get(plot.position(5., 8.).unwrap()).unwrap().symbol, '░');
    assert_eq!(b.get(plot.position(5., 2.).unwrap()).unwrap().symbol, ' ');
}

#[test]
fn clipped_cloud_only_paints_the_cells_with_owners() {
    let chart = linear();
    let rect = Rect::new(4, 11, 130, 65);
    let axes = chart.layout(rect);
    for clip in [
        rect,
        Rect::new(7, 9, 17, 82),
        Rect::new(29, 18, 103, 14),
        Rect::new(74, 11, 1, 24),
        Rect::new(150, 21, 3, 3),
    ] {
        for mode in [Dodge::Overlay, Dodge::Horizontal, Dodge::Vertical] {
            let mut cloud = DotLayout::default();
            cloud.prepare(
                axes,
                (0..450).map(|i| {
                    PlotDot::new(
                        i,
                        (i * 13 % 163) as f64 / 16.,
                        (i * 29 % 113) as f64 / 11.,
                        (i % 4) as u16,
                    )
                }),
                mode,
            );
            let mut cell = rstui_core::Cell::new('#');
            cell.apply_style(
                Style::new()
                    .bg(Color::Blue)
                    .fg(Color::Red)
                    .add_modifier(Modifier::DIM),
            );
            let style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
            let mut buf = Buffer::filled(clip, cell);
            cloud.paint(axes, &mut buf, '·', style);
            for y in clip.y..clip.bottom() {
                for x in clip.x..clip.right() {
                    let pos = Position::new(x, y);
                    let mut expected = cell;
                    if cloud.hit_test(pos).is_some() {
                        expected.symbol = '·';
                        expected.apply_style(style);
                    }
                    assert_eq!(buf.get(pos), Some(&expected), "{clip:?} at {pos:?}");
                }
            }
        }
    }
}

#[test]
fn shallow_lines_preserve_ties_clip_and_style_in_both_directions() {
    use super::marks::{draw_line, line_cells};
    let style = Style::new()
        .fg(Color::Cyan)
        .remove_modifier(Modifier::ITALIC);
    let background = Style::new()
        .bg(Color::Blue)
        .add_modifier(Modifier::ITALIC | Modifier::BOLD);
    let compare = |area: Rect, a: Position, b: Position| {
        let mut expected = Buffer::empty(area);
        expected.paint_region(area, '-', background);
        let mut actual = expected.clone();
        draw_line(&mut actual, a, b, '·', style);
        line_cells(a, b, |p| expected.set_cell(p, '·', style));
        assert_eq!(actual, expected, "{a:?} -> {b:?} clipped to {area:?}");
    };
    for area in [
        Rect::new(5, 4, 39, 22),
        Rect::new(16, 0, 7, 9),
        Rect::new(15, 12, 1, 1),
    ] {
        for dx in 0..=48 {
            for dy in 0..=26 {
                let a = Position::new(2, 2);
                let b = Position::new(2 + dx, 2 + dy);
                let c = Position::new(2 + dx, 2);
                let d = Position::new(2, 2 + dy);
                for (start, end) in [(a, b), (b, a), (c, d), (d, c)] {
                    compare(area, start, end);
                }
            }
        }
    }
    let a = Position::new(0, 30_000);
    let b = Position::new(u16::MAX, 0);
    let corner = Rect::new(65_500, 0, 35, 30);
    compare(corner, a, b);
    compare(corner, b, a);
}
