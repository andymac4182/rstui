//! Shared invariants for clipped and translated full- and partial-cell bars.
use rstui_core::{Buffer, Color, Modifier, Position, Rect, Style, Widget};
use rstui_widgets::{
    Bar, BarChart, BarChartDirection, Funnel, FunnelStage, Violin, ViolinChart, ViolinOrientation,
    Waterfall, WaterfallDirection, WaterfallStep,
    canvas::Marker,
    scatter_plot::{ScatterPlot, Series},
};

fn verify_coordinates(widget: &(impl Widget + Clone), width: u16, height: u16) {
    let full = Rect::new(0, 0, width, height);
    let draw = |outer: Rect, area: Rect| {
        let mut buf = Buffer::empty(area);
        buf.paint_region(
            area,
            '~',
            Style::new().bg(Color::Blue).add_modifier(Modifier::BOLD),
        );
        widget.clone().render(outer, &mut buf);
        buf
    };
    let expected = draw(full, full);
    // Deliberately overshoot the right and bottom ends of the coordinate
    // space. The last addressable column and row are u16::MAX - 1.
    let x = u16::MAX - width;
    let y = u16::MAX - height;
    let edge = Rect::new(x, y, width + 7, height + 13);
    for region in [
        Rect::new(x, y, width, height),
        Rect::new(x + width / 4, y + height / 3, width / 2, height / 2),
    ] {
        let actual = draw(edge, region);
        for row in region.top()..region.bottom() {
            for col in region.left()..region.right() {
                assert_eq!(
                    actual.get(Position::new(col, row)),
                    expected.get(Position::new(col - x, row - y)),
                    "at ({col}, {row}) inside {region:?}"
                );
            }
        }
    }
}

#[test]
fn cropped_bands_match_the_complete_chart_even_at_the_coordinate_limit() {
    let style = Style::new().fg(Color::Cyan).remove_modifier(Modifier::BOLD);
    let bars = [Bar::new(u64::MAX, "λ"), Bar::new(u64::MAX / 3, "Second")];
    let steps = [
        WaterfallStep::delta(i64::MIN, "First"),
        WaterfallStep::delta(i64::MAX, "Rise"),
        WaterfallStep::delta(i64::MAX, "Peak"),
        WaterfallStep::total("Total"),
    ];
    let stages = [
        FunnelStage::new(u64::MAX, "Start"),
        FunnelStage::new(u64::MAX / 3, "Next"),
    ];
    let violins = [Violin::new("µs", vec![0.4, 0.7, 1., 0.14, 0.01, 0.]).median(0.65)];
    for (w, h) in [(1, 1), (2, 3), (33, 9), (400, 120), (659, 41)] {
        for direction in [BarChartDirection::Vertical, BarChartDirection::Horizontal] {
            verify_coordinates(
                &BarChart::from_slice(&bars)
                    .direction(direction)
                    .bar_width(13)
                    .style(style),
                w,
                h,
            );
        }
        for direction in [WaterfallDirection::Vertical, WaterfallDirection::Horizontal] {
            verify_coordinates(
                &Waterfall::from_slice(&steps)
                    .direction(direction)
                    .style(style),
                w,
                h,
            );
        }
        for orientation in [ViolinOrientation::Vertical, ViolinOrientation::Horizontal] {
            verify_coordinates(
                &ViolinChart::from_slice(&violins)
                    .orientation(orientation)
                    .style(style),
                w,
                h,
            );
        }
        let plot = Funnel::from_slice(&stages).reversed().style(style);
        verify_coordinates(&plot, w, h);
        verify_coordinates(&plot.horizontal(), w, h);
    }
}

#[test]
fn dense_grids_and_sparse_flows_clip_at_the_coordinate_limit() {
    use rstui_widgets::{
        Heatmap, Histogram, HistogramBucket, Percentile, Sankey, SankeyLink, SankeyNode, Treemap,
        TreemapTile,
    };
    let nodes = [SankeyNode::new(0, "in"), SankeyNode::new(u16::MAX, "out")];
    let links = [SankeyLink::new(0, 1, u64::MAX)];
    let tiles = [
        TreemapTile::new(7, Color::Red, "Ä"),
        TreemapTile::new(4, Color::Green, "next"),
        TreemapTile::new(1, Color::Blue, "end"),
    ];
    let buckets = [
        HistogramBucket::new(u64::MAX, "a"),
        HistogramBucket::new(u64::MAX, "b"),
    ];
    let markers = [Percentile::new(0.99, "p99")];
    for (w, h) in [(1, 1), (2, 3), (37, 9), (400, 120)] {
        let values: Vec<_> = (0..usize::from(w) * usize::from(h))
            .map(|i| (i % 256) as f64)
            .collect();
        let grid = Heatmap::new(&values, usize::from(w));
        verify_coordinates(&grid, w, h);
        verify_coordinates(
            &grid
                .glyph_ramp(false)
                .low_color(Color::Rgb(42, 83, 108))
                .high_color(Color::Rgb(239, 115, 52)),
            w,
            h,
        );
        verify_coordinates(&Sankey::new(&nodes, &links), w, h);
        verify_coordinates(&Treemap::from_slice(&tiles).padding(1), w, h);
        verify_coordinates(&Histogram::new(&buckets).percentiles(&markers), w, h);
    }
}

#[test]
fn mixed_scatter_markers_preserve_colors_and_the_styled_background() {
    let pts = [(0., 0.), (0.5, 0.7), (0.5, 0.71), (1., 1.)];
    let series = [
        Series::new(&pts, Color::Red),
        Series::new(&pts[1..3], Color::White).marker(Marker::HalfBlock),
        Series::new(&pts[..1], Color::Yellow).marker(Marker::Dot),
        Series::new(&pts[3..], Color::Magenta).marker(Marker::Block),
    ];
    let plot = ScatterPlot::from_slice(&series).style(Style::new().bg(Color::Black));
    verify_coordinates(&plot, 400, 120);
    let mut buf = Buffer::empty(Rect::new(0, 0, 32, 10));
    plot.render(buf.area(), &mut buf);
    for (at, glyph, color) in [((6, 7), '•', Color::Yellow), ((31, 0), '█', Color::Magenta)] {
        let cell = buf.get(Position::new(at.0, at.1)).unwrap();
        assert_eq!(
            (cell.symbol, cell.fg, cell.bg),
            (glyph, color, Color::Black)
        );
    }
}

#[test]
fn large_collections_retain_the_first_bands_instead_of_wrapping_the_count() {
    let count = 1 + usize::from(u16::MAX);
    let rect = Rect::new(0, 0, 32, 4);
    let mut buf = Buffer::empty(rect);
    let mut stages = vec![FunnelStage::default(); count];
    stages[0] = FunnelStage::new(u64::MAX, "f");
    let plot = Funnel::from_slice(&stages).reversed();
    assert_eq!(plot.stage_area(rect, 0), Some(Rect::new(0, 3, 32, 1)));
    assert_eq!(plot.stage_area(rect, 4), None);
    plot.render(rect, &mut buf);
    assert_eq!(buf.get(Position::new(31, 3)).unwrap().symbol, '█');

    let mut steps = vec![WaterfallStep::default(); count];
    steps[0] = WaterfallStep::delta(i64::MAX, "a");
    Waterfall::from_slice(&steps).render(rect, &mut buf);
    assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '█');
    buf.reset();
    let mut violins = vec![Violin::default(); count];
    violins[0] = Violin::new("v", vec![1.]);
    ViolinChart::from_slice(&violins)
        .orientation(ViolinOrientation::Vertical)
        .render(rect, &mut buf);
    assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '█');
}

#[test]
fn a_long_first_label_cannot_paint_over_the_next_band() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 10, 3));
    let groups = [
        Violin::new("μ".repeat(65_536), vec![]),
        Violin::new("s", vec![]),
    ];
    ViolinChart::from_slice(&groups)
        .orientation(ViolinOrientation::Vertical)
        .render(buf.area(), &mut buf);
    let row: String = (0..10)
        .map(|x| buf.get(Position::new(x, 2)).unwrap().symbol)
        .collect();
    assert_eq!(row, "μμμμμs    ");
}
