fn bar_draws_updates() {
    use rstui_core::{Buffer, Position, Rect, Widget};
    use rstui_widgets::{
        Bar, BarChart, BarChartDirection, Funnel, FunnelStage, Violin, ViolinChart,
        ViolinOrientation, Waterfall, WaterfallDirection, WaterfallStep,
    };
    let rect = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(rect);

    // These counts used to wrap when narrowed to a terminal dimension.
    let n = usize::from(u16::MAX) + 1;
    let mut stages = vec![FunnelStage::default(); n];
    stages[0] = FunnelStage::new(u64::MAX, "Start");
    let mut bars = vec![Bar::default(); n];
    bars[0] = Bar::new(u64::MAX, "Start");
    let mut data = vec![Violin::default(); n];
    data[0] = Violin::new("Top", vec![1., 0.25, 0.5, 0.]);
    let mut steps = vec![WaterfallStep::default(); n];
    steps[0] = WaterfallStep::delta(i64::MAX, "Start");
    steps[1] = WaterfallStep::delta(i64::MIN, "Next");

    let start = snapshot();
    for horizontal in [false, true] {
        let mut plot = Funnel::from_slice(&stages).reversed();
        if horizontal {
            plot = plot.horizontal();
        }
        assert_eq!(plot.hit_test(rect, Position::new(399, 119)), Some(0));
        plot.render(rect, &mut buf);
        BarChart::from_slice(&bars)
            .direction(if horizontal {
                BarChartDirection::Horizontal
            } else {
                BarChartDirection::Vertical
            })
            .render(rect, &mut buf);
        Waterfall::from_slice(&steps)
            .direction(if horizontal {
                WaterfallDirection::Horizontal
            } else {
                WaterfallDirection::Vertical
            })
            .render(rect, &mut buf);
        ViolinChart::from_slice(&data)
            .orientation(if horizontal {
                ViolinOrientation::Horizontal
            } else {
                ViolinOrientation::Vertical
            })
            .render(rect, &mut buf);
    }
    check_allocations(
        start,
        "65,536-stage bar, funnel, violin and waterfall charts without a warmup draw",
    );
}
