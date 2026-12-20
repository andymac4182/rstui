fn canvas_pixels_updates() {
    use rstui_core::{Buffer, Color, Position, Rect, Widget};
    use rstui_widgets::{Canvas, CanvasPixels, Marker, Painter, Shape};

    // A borrowed scan line can be reused across frames and layers.
    struct Lines {
        row: [Color; 400],
        parity: usize,
    }
    impl Shape for Lines {
        fn draw(&self, painter: &mut Painter) {
            for y in (self.parity..240).step_by(2) {
                painter.paint_row(0, y, &self.row);
            }
        }
    }
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut pixels = CanvasPixels::with_capacity(400 * 120);
    let mut top = Lines {
        row: [Color::Red; 400],
        parity: 0,
    };
    let bottom = Lines {
        row: [Color::Blue; 400],
        parity: 1,
    };
    let start = snapshot();
    // No RenderCache, including the first draw and changes of size.
    for i in 0..128 {
        top.row[0] = Color::Indexed(i as u8);
        let rect = if i % 2 == 0 {
            area
        } else {
            Rect::new(1, 5, 335, 103)
        };
        Canvas::default()
            .marker(Marker::HalfBlock)
            .pixels(&mut pixels)
            .paint(|ctx| {
                ctx.draw(&top);
                ctx.draw(&bottom);
            })
            .render(rect, &mut buf);
        Canvas::default()
            .marker(Marker::HalfBlock)
            .paint(|ctx| {
                ctx.draw(&top);
                ctx.draw(&bottom);
            })
            .render(rect, &mut buf);
        let cell = buf.get(Position::new(rect.x, rect.y)).unwrap();
        assert_eq!(
            (cell.symbol, cell.fg, cell.bg),
            ('▀', top.row[0], Color::Blue)
        );
        Canvas::default()
            .single_ink(Color::Green)
            .paint(|ctx| ctx.draw(&bottom))
            .render(rect, &mut buf);
        let cell = buf.get(Position::new(rect.x, rect.y)).unwrap();
        assert_eq!((cell.symbol, cell.fg), ('▄', Color::Green));
    }
    check_allocations(
        start,
        "prepared, local mixed and single-ink Canvas layers, including the first draw",
    );
}
