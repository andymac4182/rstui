//! Quiet hours · 08:00 to 18:00. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, RangeSlider, RangeState};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(52, 4)).unwrap();
    let mut hours = RangeState::new(0, 24, [8, 17]);
    hours.select(1);
    hours.move_by(1);
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Quiet hours · 08:00 to 18:00");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(RangeSlider::new(&hours), area);
            frame.render_widget(
                "0           6            12          18         24",
                rstui_core::Rect::new(1, 2, 50, 1),
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
