//! Refresh interval (seconds). See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, NumberField, NumberInput};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(42, 3)).unwrap();
    let mut value = NumberField::new(30, 1, 120);
    value.step(5).unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Refresh interval (seconds)");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(NumberInput::new(&value).focused(true), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
