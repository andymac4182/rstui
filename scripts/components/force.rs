fn force_updates() {
    use rstui_core::{Buffer, Rect, Style, Widget};
    use rstui_widgets::{ForceLayout, Plot, PlotLayer, PlotMark, PlotScale};
    let mut layout = ForceLayout::new(
        (0..2048).map(|i| ForceLayout::seed(i, i as usize, 2048)),
        (1..2048).map(|i| (i / 2, i)),
    )
    .unwrap();
    let s = PlotScale::linear(0., 1.);
    let chart = Plot::new(s, s).axes(false);
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut step = |i: u16| {
        layout.pin(0, f64::from(i) / 120., 0.5);
        layout.step();
        let layers = [
            PlotLayer::new(PlotMark::Segments(layout.segments()), Style::new()),
            PlotLayer::new(PlotMark::Points(layout.points()), Style::new()),
        ];
        buf.reset();
        chart.layers(&layers).render(area, &mut buf);
        std::hint::black_box(&buf);
    };
    step(0);
    let start = snapshot();
    for i in 1..=120 {
        step(i);
    }
    check_allocations(start, "2,048 moving nodes, pinned drag and links");
}
