//! Quiet hours · 08:00 to 18:00. See the `inbox` example in `rstui` for live input.

use rstui_core::{Style, Terminal, TestBackend};
use rstui_widgets::{Block, RangeSlider, RangeState, RangeTick};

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
            let ticks = [
                RangeTick::new(0, "0"),
                RangeTick::new(6, "6"),
                RangeTick::new(12, "12"),
                RangeTick::new(18, "18"),
                RangeTick::new(24, "24"),
            ];
            frame.render_widget(RangeSlider::new(&hours).ticks(&ticks, Style::new()), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
