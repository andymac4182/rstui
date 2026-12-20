fn bar_hits_updates() {
    use rstui_core::{Color, Position, Rect, Terminal, TestBackend};
    use rstui_widgets::{
        Bar, BarChart, BarChartDirection, BarHit, Block, Heatmap, Histogram, HistogramBucket,
        HistogramHit, Percentile, PieChart, Slice, StackMode, StackedBar, StackedBarChart,
    };
    let bars = [Bar::new(30, "Jobs"), Bar::new(80, "Web")];
    let data = [StackedBar::new(
        "Services",
        vec![(3, Color::Magenta), (5, Color::Green), (8, Color::Blue)],
    )];
    let slices = [
        Slice::new(28, Color::Green, "Ready"),
        Slice::new(72, Color::Blue, "Waiting"),
    ];
    let buckets = [
        HistogramBucket::new(u64::MAX, "a"),
        HistogramBucket::new(u64::MAX, "b"),
    ];
    let pcts = [Percentile::new(0.95, "p95")];
    let values = [0.1, 0.8, 0.5];
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let upper = Rect::new(0, 0, 200, 60);
    let lower = Rect::new(0, 60, 200, 60);
    let disc = Rect::new(200, 0, 200, 120);
    let start = snapshot();
    for i in 0..100 {
        let direction = if i % 2 == 0 {
            BarChartDirection::Horizontal
        } else {
            BarChartDirection::Vertical
        };
        let mode = if i % 4 < 2 {
            StackMode::Grouped
        } else {
            StackMode::Stacked
        };
        let bar = BarChart::from_slice(&bars)
            .bar_width(26)
            .direction(direction);
        let stack = StackedBarChart::from_slice(&data)
            .mode(mode)
            .direction(direction)
            .bar_width(48);
        let pie = PieChart::from_slice(&slices)
            .legend(true)
            .donut(Some(0.25))
            .block(Block::bordered());
        let (first, segment) = match direction {
            BarChartDirection::Horizontal => (Position::new(20, 5), Position::new(20, 80)),
            BarChartDirection::Vertical => (Position::new(18, 50), Position::new(14, 117)),
        };
        assert_eq!(bar.hit_test(upper, first), Some(BarHit::Bar(0)));
        assert!(matches!(
            stack.hit_test(lower, segment),
            Some(BarHit::Segment { bar: 0, .. })
        ));
        assert_eq!(pie.hit_test(disc, Position::new(395, 2)), Some(1));
        assert_eq!(pie.hit_test(disc, Position::new(350, 45)), Some(0));
        let hist = Histogram::new(&buckets).percentiles(&pcts);
        let grid = Heatmap::new(&values, 2).cell_width(3);
        assert_eq!(
            hist.hit_test(upper, Position::new(6, 0)),
            Some(HistogramHit::Percentile {
                bucket: 1,
                marker: 0
            })
        );
        assert_eq!(grid.hit_test(lower, Position::new(2, 61)), Some(2));
        assert_eq!(grid.hit_test(lower, Position::new(4, 61)), None);
        terminal
            .draw(|f| {
                f.render_widget(bar, upper);
                f.render_widget(stack, lower);
                f.render_widget(pie, disc);
            })
            .unwrap();
    }
    check_allocations(start, "chart hit testing and terminal frames");
}
