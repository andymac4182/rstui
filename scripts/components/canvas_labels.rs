fn canvas_labels_updates() {
    use rstui_core::{Buffer, Color, Line, Rect, Span, Style, Widget};
    use rstui_widgets::{Canvas, Marker, RenderCache};
    let area = Rect::new(3, 6, 400, 120);
    let mut buf = Buffer::empty(area);
    let rich = Line::from(vec![
        Span::raw(" 42"),
        Span::styled("⚡", Style::new().fg(Color::Cyan)),
    ]);
    let borrowed = String::from("Reading value");
    let mut cache = RenderCache::new();
    let mut paint = |i: usize| {
        buf.reset();
        cache.scope(|| {
            Canvas::default()
                .x_bounds([0., 399.])
                .y_bounds([0., 119.])
                .marker(Marker::Block)
                .paint(|ctx| {
                    for y in 0..120 {
                        for col in 0..10 {
                            let x = f64::from(col * 36);
                            ctx.print_str(x, f64::from(y), &borrowed);
                            ctx.print_line(x + 13., f64::from(y), &rich);
                            ctx.print_runs(
                                x + 17.,
                                f64::from(y),
                                [(if i % 2 == 0 { " stable" } else { " active" }, Style::new())],
                            );
                        }
                    }
                })
                .render(area, &mut buf)
        });
        std::hint::black_box(&buf);
    };
    paint(0);
    paint(1);
    let start = snapshot();
    for i in 0..100 {
        paint(i);
    }
    check_allocations(start, "3,600 borrowed Canvas labels above the final layer");
}
