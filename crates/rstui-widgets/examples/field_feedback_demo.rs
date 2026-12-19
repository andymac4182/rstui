//! Create channel. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, FieldFeedback, FormState};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(51, 5)).unwrap();
    let mut form = FormState::new();
    form.register(1, "Channel");
    form.touch(1);
    form.validate(1, Err("This name is already in use".into()));
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Create channel");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget("Name", area);
            frame.render_widget("general", rstui_core::Rect::new(1, 2, 49, 1));
            frame.render_widget(
                FieldFeedback::new(form.field(1).unwrap()).hint("Lowercase letters"),
                rstui_core::Rect::new(1, 3, 49, 1),
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
