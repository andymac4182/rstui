//! Review your changes. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, ErrorSummary, FormState};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(55, 5)).unwrap();
    let mut form = FormState::new();
    for (id, label, message) in [
        (1, "Channel", "Already in use"),
        (2, "Owner", "Select an owner"),
        (3, "Topic", "Enter a topic"),
    ] {
        form.register(id, label);
        form.touch(id);
        form.validate(id, Err(message.into()));
    }
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Review your changes");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(ErrorSummary::new(&form).window(0, Some(2)), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
