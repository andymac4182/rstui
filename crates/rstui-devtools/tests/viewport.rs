//! Count the full resize, including the display surface and both framebuffers.

mod budget;

use rstui_core::{Cell, Color, Position, Rect, Style, Terminal, TestBackend};

#[test]
fn drag_within_an_existing_viewport_capacity() {
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let sizes = [(240, 80), (400, 120), (200, 140), (0, 0), (400, 120)];
    budget::measure("live resize", |i| {
        let (w, h) = sizes[i % sizes.len()];
        let area = Rect::new(0, 0, w, h);
        let grip = Position::new(w / 2, h / 2);
        terminal.backend_mut().resize(w, h);
        terminal
            .draw(|frame| {
                assert_eq!(frame.area(), area);
                frame
                    .buffer_mut()
                    .set_cell(grip, '│', Style::new().fg(Color::Cyan));
            })
            .unwrap();
        let view = terminal.backend().buffer();
        assert_eq!(view.area(), area);
        if !area.is_empty() {
            assert_eq!(view.get(grip).unwrap().symbol, '│');
            assert_eq!(view.get(Position::ORIGIN), Some(&Cell::EMPTY));
        }
    });
}
