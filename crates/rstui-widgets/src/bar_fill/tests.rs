use super::*;
use crate::{Bar, BarChart, BarHit, StackMode, StackedBar, StackedBarChart};
use rstui_core::{Color, Widget};

#[test]
fn bar_targets_follow_fractional_leading_cells_and_clipped_categories() {
    // Encoding the category and series in the color tells us which
    // paint operation was visible, including within a stack boundary.
    let values = [[1, 2, 1], [30, 20, 50], [70, 0, 90], [0, 0, 0], [1, 55, 1]];
    let bars: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let segments = v
                .iter()
                .enumerate()
                .map(|(j, &n)| (n, Color::Indexed((3 * i + j) as u8)))
                .collect();
            StackedBar::new(format!("G{i}"), segments)
        })
        .collect();
    let singles: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(i, v)| Bar::new(v[0], format!("G{i}")))
        .collect();
    for (w, h) in [(1, 1), (3, 2), (19, 12), (26, 19), (43, 26)] {
        let area = Rect::new(5, 9, w, h);
        for dir in [BarChartDirection::Vertical, BarChartDirection::Horizontal] {
            for width in [1, 2, 5, 9] {
                let single = BarChart::from_slice(&singles)
                    .direction(dir)
                    .bar_width(width)
                    .bar_gap(1)
                    .max(Some(90))
                    .bar_style(Style::new().fg(Color::Red));
                let mut base = Buffer::empty(area);
                single.clone().render(area, &mut base);
                for p in area.positions() {
                    let hit = single.hit_test(area, p);
                    let cell = base.get(p).unwrap();
                    assert_eq!(matches!(hit, Some(BarHit::Bar(_))), cell.fg == Color::Red);
                    if cell.symbol.is_ascii_alphanumeric() {
                        assert!(matches!(hit, Some(BarHit::Label(_))));
                    }
                    if let Some(hit) = hit {
                        let offset = if dir == BarChartDirection::Vertical {
                            p.x - area.x
                        } else {
                            p.y - area.y
                        };
                        assert_eq!(hit.index(), usize::from(offset / (width + 1)));
                    }
                }
                for mode in [StackMode::Grouped, StackMode::Stacked] {
                    let chart = StackedBarChart::from_slice(&bars)
                        .direction(dir)
                        .mode(mode)
                        .bar_width(width)
                        .bar_gap(1)
                        .max(Some(100));
                    let mut buf = Buffer::empty(area);
                    chart.clone().render(area, &mut buf);
                    for p in area.positions() {
                        let hit = chart.hit_test(area, p);
                        let cell = buf.get(p).unwrap();
                        match cell.fg {
                            Color::Indexed(i) => {
                                let bar = usize::from(i / 3);
                                assert_eq!(
                                    hit,
                                    Some(BarHit::Segment {
                                        bar,
                                        segment: usize::from(i % 3)
                                    })
                                );
                            }
                            _ if cell.symbol != ' ' => {
                                assert!(matches!(hit, Some(BarHit::Label(_))))
                            }
                            _ => assert!(matches!(hit, None | Some(BarHit::Label(_)))),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn dense_groups_and_oversized_labels_do_not_wrap_to_zero() {
    let count = usize::from(u16::MAX) + 1;
    let bars = [StackedBar::new("", vec![(u64::MAX, Color::Green); count])];
    for dir in [BarChartDirection::Vertical, BarChartDirection::Horizontal] {
        let area = Rect::new(0, 0, 5, 6);
        let chart = StackedBarChart::from_slice(&bars)
            .direction(dir)
            .mode(StackMode::Grouped)
            .bar_width(5);
        let mut buf = Buffer::empty(area);
        chart.clone().render(area, &mut buf);
        for i in 0..5 {
            let point = Position::new(i, i);
            assert_eq!(
                chart.hit_test(area, point),
                Some(BarHit::Segment {
                    bar: 0,
                    segment: usize::from(i)
                })
            );
            assert_eq!(buf.get(point).unwrap().symbol, '█');
        }
    }
    let long = [StackedBar::new("x".repeat(count), vec![(1, Color::Green)])];
    let chart = StackedBarChart::from_slice(&long).direction(BarChartDirection::Horizontal);
    let area = Rect::new(0, 0, 10, 1);
    let mut buf = Buffer::empty(area);
    chart.clone().render(area, &mut buf);
    assert_eq!(buf.get(Position::new(4, 0)).unwrap().symbol, 'x');
    assert_eq!(
        chart.hit_test(area, Position::new(4, 0)),
        Some(BarHit::Label(0))
    );
    assert_eq!(
        chart.hit_test(area, Position::new(5, 0)),
        Some(BarHit::Segment { bar: 0, segment: 0 })
    );
}

#[test]
fn equal_maximum_segments_split_the_stack_and_its_targets() {
    let bars = [StackedBar::new(
        "",
        vec![(u64::MAX, Color::Red), (u64::MAX, Color::Blue)],
    )];
    let area = Rect::new(5, 3, 1, 5);
    let chart = StackedBarChart::from_slice(&bars).bar_width(1);
    let mut buf = Buffer::empty(area);
    chart.clone().render(area, &mut buf);
    for i in 0..4 {
        let p = Position::new(5, 3 + i);
        let segment = usize::from(i < 2);
        assert_eq!(buf.get(p).unwrap().fg, [Color::Red, Color::Blue][segment]);
        assert_eq!(
            chart.hit_test(area, p),
            Some(BarHit::Segment { bar: 0, segment })
        );
    }
    assert_eq!(
        chart
            .max(Some(u64::MAX))
            .hit_test(area, Position::new(5, 3)),
        Some(BarHit::Segment { bar: 0, segment: 0 })
    );
}
