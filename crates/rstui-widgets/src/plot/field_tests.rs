use super::super::{PlotLayer, PlotMark, PlotScale};
use super::*;
use rstui_core::Color;

fn view(w: u16, h: u16) -> PlotArea {
    PlotArea::new(
        Rect::new(7, 2, w, h),
        PlotScale::linear(0., f64::from(w.saturating_sub(1))),
        PlotScale::linear(f64::from(h.saturating_sub(1)), 0.),
    )
}

#[test]
fn density_agrees_with_window_sums_including_boundaries() {
    let mut field = PlotField::default();
    for (w, h) in [(1, 1), (3, 7), (11, 5)] {
        let plot = view(w, h);
        let positions = || (0..100).map(|i| (f64::from((i * 7) % w), f64::from((i * 13) % h)));
        for r in [0usize, 1, 2, 3, 11] {
            field.density(
                plot,
                positions().chain([(f64::NAN, 3.), (-20., 0.)]),
                r as u16,
            );
            let w = usize::from(w);
            let h = usize::from(h);
            let mut cells = vec![0f64; w * h];
            for (x, y) in positions() {
                cells[y as usize * w + x as usize] += 1.;
            }
            let v = r.div_ceil(2);
            for _ in 0..2 {
                let src = cells.clone();
                for y in 0..h {
                    for x in 0..w {
                        let mut sum = 0.;
                        for j in y.saturating_sub(v)..=(y + v).min(h - 1) {
                            for i in x.saturating_sub(r)..=(x + r).min(w - 1) {
                                sum += src[j * w + i];
                            }
                        }
                        cells[y * w + x] = sum / ((2 * r + 1) * (2 * v + 1)) as f64;
                    }
                }
            }
            for (i, &expected) in cells.iter().enumerate() {
                assert!((field.cells[i] - expected).abs() < 1e-10);
            }
        }
    }
    field.density(view(0, 2), [(0., 0.)], 10);
    assert_eq!(field.value_at(Position::new(7, 2)), None);
}

#[test]
fn hexagons_choose_the_nearest_staggered_center_and_count_only_visible_points() {
    let rect = view(27, 19).rect;
    for size in [0, 3, 5, 9, 20, u16::MAX] {
        let grid = HexGrid::new(rect, size);
        for y in rect.y..rect.bottom() {
            for x in rect.x..rect.right() {
                let p = Position::new(x, y);
                let distance = |i: usize| {
                    let row = i / grid.stride;
                    let col = i % grid.stride;
                    let px = f64::from(x - rect.x) * grid.scale;
                    let py = f64::from(y - rect.y) * grid.scale * 2.;
                    let cx = col as f64 - 1. + (row % 2) as f64 * 0.5;
                    let cy = row as f64 * HexGrid::STEP;
                    (cx - px).powi(2) + (cy - py).powi(2)
                };
                let best = distance(grid.bin(p));
                assert!(grid.bin(p) < grid.rows * grid.stride);
                assert!((0..grid.rows * grid.stride).all(|i| distance(i) + 1e-10 >= best));
            }
        }
    }
    let mut field = PlotField::default();
    field.hex_bins(
        view(27, 19),
        [(0., 0.), (1., 0.), (26., 18.), (27., 19.)],
        10,
    );
    assert_eq!(field.value_at(Position::new(7, 2)), Some(2.));
    assert_eq!(field.value_at(Position::new(33, 20)), Some(1.));
    assert_eq!(field.value_at(Position::new(6, 2)), None);
    assert_eq!(field.work.iter().sum::<f64>(), 3.);
}

#[test]
fn thresholds_can_repaint_contours_without_rebinning() {
    let plot = view(13, 9);
    let mut field = PlotField::default();
    field.sample(plot, |x, y| {
        if x == 6. && y == 4. {
            f64::INFINITY
        } else {
            x - y
        }
    });
    let bands = [
        FieldBand::new(0., 'a', Style::new()),
        FieldBand::new(3., 'b', Style::new().fg(Color::Yellow)),
    ];
    for mode in [FieldMode::Filled, FieldMode::Contours] {
        assert!(field.palette(&bands, mode));
        assert!(!field.palette(&[bands[1], bands[0]], mode));
        assert!(!field.palette(&[bands[1]; 2], mode));
        let mut buf = Buffer::empty(plot.rect);
        plot.paint(
            &mut buf,
            PlotLayer::new(PlotMark::Field(&field), Style::new()),
        );
        let code = |p| {
            field
                .value_at(p)
                .map_or(0, |v| bands.partition_point(|b| b.low <= v))
        };
        for y in 2..11 {
            for x in 7..20 {
                let p = Position::new(x, y);
                let adjacent = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                    .map(|(x, y)| Position::new(x, y));
                let id = if mode == FieldMode::Filled
                    || adjacent
                        .into_iter()
                        .any(|q| plot.rect.contains(q) && code(q) < code(p))
                {
                    code(p).checked_sub(1)
                } else {
                    None
                };
                assert_eq!(field.hit_test(p), id);
                assert_eq!(
                    buf.get(p).unwrap().symbol,
                    id.map_or(' ', |i| bands[i].symbol)
                );
            }
        }
        let stale = view(12, 9);
        let mut buf = Buffer::empty(stale.rect);
        stale.paint(
            &mut buf,
            PlotLayer::new(PlotMark::Field(&field), Style::new()),
        );
        assert_eq!(buf, Buffer::empty(stale.rect));
    }
    assert!(field.palette(&[], FieldMode::Filled));
    assert_eq!(field.hit_test(Position::new(7, 2)), None);
}
