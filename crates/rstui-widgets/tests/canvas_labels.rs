//! Differential check of borrowed label order, layer composition and
//! viewport clipping with all Canvas marker densities.
use rstui_core::{Buffer, Color, Line, Modifier, Rect, Span, Style, Widget};
use rstui_widgets::{Canvas, Marker, RenderCache};

#[test]
fn clips_borrowed_labels_like_a_full_screen_across_all_densities() {
    let full = Rect::new(4, 2, 84, 20);
    let mut cache = RenderCache::new();
    let mut expected = Buffer::empty(full);
    for marker in [
        Marker::Block,
        Marker::Dot,
        Marker::HalfBlock,
        Marker::Braille,
    ] {
        for count in [0, 1, 8, 9, 17, 16, 42, 311, 5] {
            let name = format!("unit {count} Δ");
            let pending = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
            let line = Line::from(vec![
                Span::raw("ログ "),
                Span::styled(name.as_str(), pending),
            ]);
            let render = |buf: &mut Buffer| {
                Canvas::default()
                    .marker(marker)
                    .x_bounds([0., 83.])
                    .y_bounds([0., 19.])
                    .background(Style::new().bg(Color::Blue))
                    .paint(|ctx| {
                        for i in 0..count {
                            let x = f64::from(i * 73 % 84);
                            let y = f64::from(i * 11 % 20);
                            if i % 2 == 0 {
                                ctx.print_line(x, y, &line);
                            } else {
                                ctx.print_runs(
                                    x,
                                    y,
                                    [(name.as_str(), pending), ("✓", Style::new())],
                                );
                            }
                            if i == 10 {
                                ctx.layer();
                            }
                        }
                    })
                    .render(full, buf);
            };
            expected.reset();
            render(&mut expected);
            for clipped in [
                Rect::new(0, 0, 0, 0),
                Rect::new(7, 3, 7, 9),
                Rect::new(44, 15, 40, 4),
                full,
            ] {
                let mut actual = Buffer::empty(clipped);
                cache.scope(|| render(&mut actual));
                for pos in clipped.positions() {
                    assert_eq!(
                        actual.get(pos),
                        expected.get(pos),
                        "{marker:?}, {count} labels at {pos:?}"
                    );
                }
            }
        }
    }
}
